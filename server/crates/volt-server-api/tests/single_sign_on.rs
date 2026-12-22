//! Single sign-on from the outside: a stand-in OpenID Connect provider, and browsers
//! that go there and come back.

mod support;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::State;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::EncodePrivateKey;
use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::audit::model::ActionContext;
use volt_server_core::identity::model::CreateUserCommand;
use volt_server_core::identity::profile::{AgeGroup, PinChange};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

const HOME: [u8; 4] = [192, 168, 1, 40];
const INTERNET: [u8; 4] = [203, 0, 113, 9];
const ADDRESS: &str = "https://volt.example.com";

const SAVE: &str = "mutation($input:SingleSignOnInput!){setSingleSignOn(input:$input)}";
const SETTINGS: &str = "{singleSignOnSettings{enabled issuer hasClientSecret connectedAccounts accountsWithoutPassword libraryIds}}";
const START: &str = "mutation($address:String!){startSingleSignOn(address:$address)}";
const CONNECT: &str = "mutation($password:String!,$address:String!){startSingleSignOnConnection(currentPassword:$password,address:$address)}";
const FINISH: &str =
    "mutation($input:FinishSingleSignOnInput!){finishSingleSignOn(input:$input){userId}}";
const REFRESH: &str =
    "mutation{refreshBrowserSession{accessToken viewer{id username displayName role}}}";
const MINE: &str = "{mySingleSignOn{provider{name} connectedAs hasPassword}}";
const SIGN_IN: &str =
    "mutation($input:SignInInput!){signInBrowser(input:$input){accessToken viewer{id}}}";

#[derive(Default)]
struct Behaviour {
    person: Value,
    codes: HashMap<String, HashMap<String, String>>,
    broken: bool,
    wrong_nonce: bool,
    email_in_user_info_only: bool,
}

/// Hands out one code per trip and checks what a real provider checks.
#[derive(Clone)]
struct Idp {
    issuer: String,
    key: Arc<EncodingKey>,
    public: Value,
    behaviour: Arc<Mutex<Behaviour>>,
}

impl Idp {
    async fn start() -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let secret = p256::SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let point = secret.public_key().to_encoded_point(false);
        let idp = Self {
            issuer: format!("http://{}/o/volt/", listener.local_addr()?),
            key: Arc::new(EncodingKey::from_ec_der(secret.to_pkcs8_der()?.as_bytes())),
            public: json!({
                "kty": "EC", "crv": "P-256", "kid": "one", "use": "sig",
                "x": URL_SAFE_NO_PAD.encode(point.x().context("x")?),
                "y": URL_SAFE_NO_PAD.encode(point.y().context("y")?),
            }),
            behaviour: Arc::default(),
        };
        let router = Router::new()
            .route("/o/volt/.well-known/openid-configuration", get(discovery))
            .route(
                "/o/volt/keys",
                get(|State(idp): State<Idp>| async move {
                    // A kind of key that nobody knows yet must not get in the way.
                    Json(json!({ "keys": [{ "kty": "NEW", "kid": "zero" }, idp.public] }))
                }),
            )
            .route("/o/volt/token", post(token))
            .route("/o/volt/me", get(me))
            .with_state(idp.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(idp)
    }

    fn is(&self, person: Value) {
        self.behaviour.lock().person = person;
    }

    /// What somebody approving the sign-in in their browser leads to: a code.
    fn approve(&self, url: &str) -> Result<(String, String)> {
        let query: HashMap<String, String> =
            url::Url::parse(url)?.query_pairs().into_owned().collect();
        anyhow::ensure!(
            url.starts_with(&format!("{}authorize?", self.issuer)),
            "{url}"
        );
        anyhow::ensure!(query["redirect_uri"] == format!("{ADDRESS}/player/sso"));
        anyhow::ensure!(query["code_challenge_method"] == "S256");
        let state = query["state"].clone();
        let code = uuid::Uuid::now_v7().to_string();
        self.behaviour.lock().codes.insert(code.clone(), query);
        Ok((state, code))
    }
}

async fn discovery(State(idp): State<Idp>) -> Response {
    if idp.behaviour.lock().broken {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let at = |path: &str| format!("{}{path}", idp.issuer);
    Json(json!({
        "issuer": idp.issuer, "authorization_endpoint": at("authorize"),
        "token_endpoint": at("token"), "jwks_uri": at("keys"), "userinfo_endpoint": at("me"),
    }))
    .into_response()
}

async fn token(
    State(idp): State<Idp>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let refuse =
        |error: &str| (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response();
    // volt:s3cret
    if headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        != Some("Basic dm9sdDpzM2NyZXQ=")
    {
        return refuse("invalid_client");
    }
    let mut behaviour = idp.behaviour.lock();
    let Some(asked) = behaviour.codes.remove(&form["code"]) else {
        return refuse("invalid_grant");
    };
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
    if challenge != asked["code_challenge"] || form["redirect_uri"] != asked["redirect_uri"] {
        return refuse("invalid_grant");
    }
    let now = volt_model::common::time::TimestampMs::now().0 / 1000;
    let mut claims = behaviour.person.clone();
    if behaviour.email_in_user_info_only {
        claims = json!({ "sub": claims["sub"] });
    }
    claims["iss"] = json!(idp.issuer);
    claims["aud"] = json!(asked["client_id"]);
    claims["exp"] = json!(now + 60);
    claims["nonce"] = if behaviour.wrong_nonce {
        json!("other")
    } else {
        json!(asked["nonce"])
    };
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some("one".into());
    let id_token = encode(&header, &claims, &idp.key).unwrap();
    Json(json!({ "id_token": id_token, "access_token": "access", "token_type": "Bearer" }))
        .into_response()
}

async fn me(State(idp): State<Idp>, headers: HeaderMap) -> Response {
    if headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        != Some("Bearer access")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(idp.behaviour.lock().person.clone()).into_response()
}

/// One browser: its cookies, its approval and where it is.
struct Browser<'a> {
    server: &'a Server,
    peer: [u8; 4],
    client: String,
    cookies: Mutex<HashMap<String, String>>,
    bearer: Mutex<Option<String>>,
}

impl Browser<'_> {
    async fn ask(&self, query: &str, variables: Value) -> Result<Value> {
        let cookies = self
            .cookies
            .lock()
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        let mut request = Request::builder()
            .method("POST")
            .uri("/graphql")
            .header(CONTENT_TYPE, "application/json")
            .header("x-volt-client", &self.client)
            .header(COOKIE, cookies);
        if let Some(token) = &*self.bearer.lock() {
            request = request.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = self
            .server
            .router
            .clone()
            .layer(MockConnectInfo(SocketAddr::from((self.peer, 4800))))
            .oneshot(request.body(Body::from(
                json!({ "query": query, "variables": variables }).to_string(),
            ))?)
            .await?;
        for cookie in response.headers().get_all(SET_COOKIE) {
            let cookie = cookie.to_str()?;
            assert!(cookie.contains("HttpOnly; SameSite=Strict"), "{cookie}");
            let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
            self.cookies.lock().insert(name.into(), value.into());
        }
        Ok(serde_json::from_slice(
            &to_bytes(response.into_body(), usize::MAX).await?,
        )?)
    }

    /// Goes to the provider and brings back a state and a code.
    async fn trip(&self) -> Result<(String, String)> {
        let started = self.ask(START, json!({ "address": ADDRESS })).await?;
        let url = started["data"]["startSingleSignOn"]
            .as_str()
            .with_context(|| started.to_string())?;
        self.server.idp.approve(url)
    }

    async fn come_back(&self, trip: &(String, String), extra: Value) -> Result<Value> {
        let mut input = json!({
            "state": trip.0, "code": trip.1,
            "device": { "clientDeviceId": "ignored", "name": "Browser", "platform": "web" },
        });
        for (name, value) in extra.as_object().context("object")? {
            input[name] = value.clone();
        }
        self.ask(FINISH, json!({ "input": input })).await
    }

    async fn sign_on(&self) -> Result<Value> {
        let trip = self.trip().await?;
        self.come_back(&trip, json!({})).await
    }

    /// Reloads the page: the session comes back from the cookie.
    async fn viewer(&self) -> Result<Value> {
        let session = self.ask(REFRESH, json!({})).await?["data"]["refreshBrowserSession"].take();
        *self.bearer.lock() = session["accessToken"].as_str().map(str::to_string);
        Ok(session["viewer"].clone())
    }

    async fn sign_in(&self, username: &str, password: &str) -> Result<Value> {
        let answer = self
            .ask(SIGN_IN, json!({ "input": { "username": username, "password": password,
                "device": { "clientDeviceId": "ignored", "name": "Browser", "platform": "web" } } }))
            .await?;
        *self.bearer.lock() = answer["data"]["signInBrowser"]["accessToken"]
            .as_str()
            .map(str::to_string);
        Ok(answer)
    }

    async fn connect(&self, password: &str) -> Result<Value> {
        let started = self
            .ask(CONNECT, json!({ "password": password, "address": ADDRESS }))
            .await?;
        let Some(url) = started["data"]["startSingleSignOnConnection"].as_str() else {
            return Ok(started);
        };
        let trip = self.server.idp.approve(url)?;
        self.come_back(&trip, json!({})).await
    }
}

fn code(answer: &Value) -> &str {
    answer["errors"][0]["extensions"]["code"]
        .as_str()
        .unwrap_or_default()
}

fn message(answer: &Value) -> &str {
    answer["errors"][0]["message"].as_str().unwrap_or_default()
}

struct Server {
    app: Arc<App>,
    router: Router,
    idp: Idp,
    films: String,
}

impl Server {
    async fn start(config: AppConfig, root: &std::path::Path) -> Result<Self> {
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Dana Owner", "secret-password")?;
        let films = root.join("Films");
        std::fs::create_dir_all(&films)?;
        let films = app
            .add_library_root(
                &app.system_actor(),
                AddLibraryRoot {
                    name: "Films".into(),
                    path: films.display().to_string(),
                    collection_type: None,
                },
            )?
            .id
            .to_string();
        Ok(Self {
            router: build_router(app.clone()),
            app,
            idp: Idp::start().await?,
            films,
        })
    }

    fn browser(&self, peer: [u8; 4]) -> Result<Browser<'_>> {
        Ok(Browser {
            server: self,
            peer,
            client: support::approved_client_token(&self.app)?,
            cookies: Mutex::default(),
            bearer: Mutex::default(),
        })
    }

    async fn owner(&self) -> Result<Browser<'_>> {
        let browser = self.browser(HOME)?;
        browser.sign_in("owner", "secret-password").await?;
        Ok(browser)
    }

    fn setup(&self, change: Value) -> Value {
        let mut input = json!({
            "enabled": true, "name": "Authentik", "issuer": self.idp.issuer, "clientId": "volt",
            "clientSecret": "s3cret", "allowHomeNetwork": true, "addresses": [ADDRESS],
            "newPeople": "NOBODY", "allLibraries": false, "libraryIds": [self.films],
        });
        for (name, value) in change.as_object().unwrap() {
            input[name] = value.clone();
        }
        json!({ "input": input })
    }

    async fn turn_on(&self, change: Value) -> Result<()> {
        let saved = self.owner().await?.ask(SAVE, self.setup(change)).await?;
        anyhow::ensure!(saved["data"]["setSingleSignOn"] == true, "{saved}");
        Ok(())
    }

    fn add_person(&self, username: &str) -> Result<volt_model::identity::ids::UserId> {
        Ok(self
            .app
            .create_user_as_with_action(
                &ActionContext::system(),
                &self.app.system_actor(),
                CreateUserCommand {
                    username: username.into(),
                    display_name: username.into(),
                    password: "their-password".into(),
                    role: AssignableRole::User,
                },
            )?
            .profile
            .id)
    }
}

fn anna() -> Value {
    json!({ "sub": "anna-1", "preferred_username": "anna", "name": "Anna B",
            "email": "Anna@example.com", "email_verified": true })
}

/// Runs a case on SQLite, and on PostgreSQL where one is available.
macro_rules! on_each_database {
    ($name:ident, $server:ident, $body:block) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $name() -> Result<()> {
            support::run_datastore_case(|config, root, _engine| async move {
                let $server = Server::start(config, &root).await?;
                $body
                Ok(())
            })
            .await
        }
    };
}

on_each_database!(
    somebody_new_joins_with_the_shared_libraries_and_no_password,
    server,
    {
        server
            .turn_on(json!({ "newPeople": "LISTED", "allowedEmails": ["example.com"] }))
            .await?;
        // The name is taken by somebody else, who must not be signed in or connected.
        let namesake = server.add_person("anna")?;
        server.idp.is(anna());

        let browser = server.browser(HOME)?;
        let joined = browser.sign_on().await?;
        let id = joined["data"]["finishSingleSignOn"]["userId"]
            .as_str()
            .with_context(|| joined.to_string())?;
        assert_ne!(id, namesake.to_string());
        let viewer = browser.viewer().await?;
        assert_eq!(
            viewer,
            json!({ "id": id, "username": "anna-2", "displayName": "Anna B", "role": "USER" })
        );
        let mine = browser.ask(MINE, json!({})).await?;
        assert_eq!(
            mine["data"]["mySingleSignOn"],
            json!({ "provider": { "name": "Authentik" }, "connectedAs": "anna@example.com", "hasPassword": false })
        );
        let access = server
            .app
            .user_library_access(&server.app.system_actor(), id.parse()?)?;
        assert_eq!(access.library_ids(), [server.films.clone()]);
        assert!(!access.is_all());

        // Coming back is the same account, from another browser too.
        let again = server.browser(HOME)?;
        assert_eq!(
            again.sign_on().await?["data"]["finishSingleSignOn"]["userId"],
            id
        );

        let settings = server.owner().await?.ask(SETTINGS, json!({})).await?;
        let settings = &settings["data"]["singleSignOnSettings"];
        assert_eq!(
            (
                &settings["connectedAccounts"],
                &settings["accountsWithoutPassword"]
            ),
            (&json!(1), &json!(1))
        );
        assert_eq!(settings["hasClientSecret"], true);

        // Without a password somebody could be locked out, so they can't become the owner.
        server.app.set_user_role(
            &server.app.system_actor(),
            id.parse()?,
            AssignableRole::Admin,
        )?;
        let transfer = "mutation($id:String!){transferOwnership(recipientId:$id,currentPassword:\"secret-password\")}";
        let refused = server
            .owner()
            .await?
            .ask(transfer, json!({ "id": id }))
            .await?;
        assert!(message(&refused).contains("VOLT password"), "{refused}");
        server
            .app
            .set_user_password(&server.app.system_actor(), id.parse()?, "a-new-password")?;
        assert_eq!(
            server
                .owner()
                .await?
                .ask(transfer, json!({ "id": id }))
                .await?["data"]["transferOwnership"],
            true
        );
    }
);

on_each_database!(strangers_stay_out, server, {
    server.idp.is(anna());
    let browser = server.browser(HOME)?;
    let start = json!({ "address": ADDRESS });
    assert_eq!(
        code(&browser.ask(START, start.clone()).await?),
        "SINGLE_SIGN_ON_OFF"
    );

    server.turn_on(json!({})).await?;
    // The same name and address as an existing account prove nothing.
    server.add_person("anna")?;
    let refused = browser.sign_on().await?;
    assert_eq!(code(&refused), "SINGLE_SIGN_ON_NOT_CONNECTED");
    assert!(
        message(&refused).starts_with("anna@example.com is not connected"),
        "{refused}"
    );
    assert!(browser.viewer().await?.is_null());

    server
        .turn_on(json!({ "newPeople": "LISTED", "allowedEmails": ["example.com"] }))
        .await?;
    let mut unconfirmed = anna();
    unconfirmed["email_verified"] = json!(false);
    server.idp.is(unconfirmed);
    assert!(message(&browser.sign_on().await?).contains("didn’t confirm"));
    let mut elsewhere = anna();
    elsewhere["email"] = json!("anna@elsewhere.com");
    server.idp.is(elsewhere);
    assert_eq!(
        code(&browser.sign_on().await?),
        "SINGLE_SIGN_ON_NOT_CONNECTED"
    );
    assert_eq!(server.app.users(&server.app.system_actor())?.len(), 2);

    // Browsers the owner hasn't approved can't even start.
    let unapproved = Browser {
        client: "nonsense".into(),
        ..server.browser(HOME)?
    };
    assert_eq!(
        code(&unapproved.ask(START, start).await?),
        "CLIENT_NOT_AUTHORIZED"
    );
});

on_each_database!(a_trip_belongs_to_one_browser_and_counts_once, server, {
    server.turn_on(json!({ "newPeople": "ANYONE" })).await?;
    server.idp.is(anna());
    let (browser, other) = (server.browser(HOME)?, server.browser(HOME)?);

    let trip = browser.trip().await?;
    other.trip().await?;
    assert_eq!(
        code(&other.come_back(&trip, json!({})).await?),
        "SINGLE_SIGN_ON_EXPIRED"
    );
    assert_eq!(
        code(&server.browser(HOME)?.come_back(&trip, json!({})).await?),
        "SINGLE_SIGN_ON_EXPIRED"
    );
    assert!(browser.come_back(&trip, json!({})).await?["errors"].is_null());
    assert_eq!(
        code(&browser.come_back(&trip, json!({})).await?),
        "SINGLE_SIGN_ON_EXPIRED"
    );

    // Two tabs at once both work.
    let (first, second) = (browser.trip().await?, browser.trip().await?);
    assert!(browser.come_back(&second, json!({})).await?["errors"].is_null());
    assert!(browser.come_back(&first, json!({})).await?["errors"].is_null());

    let trip = browser.trip().await?;
    let mixed_up = browser
        .come_back(&trip, json!({ "issuer": "https://evil.example.com" }))
        .await?;
    assert_eq!(code(&mixed_up), "SINGLE_SIGN_ON_EXPIRED");

    server.idp.behaviour.lock().wrong_nonce = true;
    assert_eq!(
        code(&browser.sign_on().await?),
        "SINGLE_SIGN_ON_UNAVAILABLE"
    );

    let elsewhere = browser
        .ask(START, json!({ "address": "https://evil.example.com" }))
        .await?;
    assert!(message(&elsewhere).contains(ADDRESS), "{elsewhere}");
});

on_each_database!(
    people_connect_their_own_account_with_their_password,
    server,
    {
        server.turn_on(json!({})).await?;
        server.add_person("anna")?;
        server.add_person("ben")?;
        server.idp.is(anna());

        let browser = server.browser(HOME)?;
        let id = browser.sign_in("anna", "their-password").await?["data"]["signInBrowser"]["viewer"]["id"].take();
        assert!(message(&browser.connect("wrong").await?).contains("Invalid current password"));
        let connected = browser.connect("their-password").await?;
        assert_eq!(
            connected["data"]["finishSingleSignOn"],
            json!({ "userId": null }),
            "{connected}"
        );
        assert_eq!(
            code(&browser.connect("their-password").await?),
            "SINGLE_SIGN_ON_CONFLICT"
        );
        assert_eq!(
            server.browser(HOME)?.sign_on().await?["data"]["finishSingleSignOn"]["userId"],
            id
        );

        // One provider account can't open two VOLT accounts.
        let ben = server.browser(HOME)?;
        ben.sign_in("ben", "their-password").await?;
        assert!(message(&ben.connect("their-password").await?).contains("another VOLT account"));

        // A trip started by one account can't finish as another.
        let started = ben
            .ask(
                CONNECT,
                json!({ "password": "their-password", "address": ADDRESS }),
            )
            .await?;
        let trip = server.idp.approve(
            started["data"]["startSingleSignOnConnection"]
                .as_str()
                .context("url")?,
        )?;
        ben.sign_in("owner", "secret-password").await?;
        assert_eq!(
            code(&ben.come_back(&trip, json!({})).await?),
            "SINGLE_SIGN_ON_EXPIRED"
        );

        // An administrator can cut the connection, but nobody else can.
        let cut = "mutation($id:String!){disconnectUserSingleSignOn(userId:$id)}";
        let ben = server.browser(HOME)?;
        ben.sign_in("ben", "their-password").await?;
        let refused = ben.ask(cut, json!({ "id": id })).await?;
        assert!(message(&refused) == "forbidden", "{refused}");
        let users = "{users{username singleSignOnAccount}}";
        assert!(!ben.ask(users, json!({})).await?["errors"].is_null());
        let owner = server.owner().await?;
        let listed = owner.ask(users, json!({})).await?;
        assert!(
            listed["data"]["users"]
                .as_array()
                .context("users")?
                .contains(
                    &json!({ "username": "anna", "singleSignOnAccount": "anna@example.com" })
                ),
            "{listed}"
        );
        assert_eq!(
            owner.ask(cut, json!({ "id": id })).await?["data"]["disconnectUserSingleSignOn"],
            true
        );
        assert_eq!(
            code(&server.browser(HOME)?.sign_on().await?),
            "SINGLE_SIGN_ON_NOT_CONNECTED"
        );
    }
);

on_each_database!(account_rules_still_hold, server, {
    server.turn_on(json!({})).await?;
    let system = server.app.system_actor();
    let id = server.add_person("anna")?;
    server.idp.is(anna());
    let browser = server.browser(HOME)?;
    browser.sign_in("anna", "their-password").await?;
    browser.connect("their-password").await?;

    // The PIN is asked for once back, without another trip.
    server.app.set_account_profile_with_action(
        &ActionContext::system(),
        &system,
        id,
        AgeGroup::Adult,
        PinChange::Set("2468".into()),
    )?;
    let browser = server.browser(HOME)?;
    let trip = browser.trip().await?;
    assert_eq!(
        code(&browser.come_back(&trip, json!({})).await?),
        "PIN_REQUIRED"
    );
    assert!(!code(&browser.come_back(&trip, json!({ "pin": "1111" })).await?).is_empty());
    assert!(browser.viewer().await?.is_null());
    assert_eq!(
        code(
            &server
                .browser(HOME)?
                .come_back(&trip, json!({ "pin": "2468" }))
                .await?
        ),
        "SINGLE_SIGN_ON_EXPIRED"
    );
    assert!(browser.come_back(&trip, json!({ "pin": "2468" })).await?["errors"].is_null());
    assert_eq!(browser.viewer().await?["username"], "anna");
    server.app.set_account_profile_with_action(
        &ActionContext::system(),
        &system,
        id,
        AgeGroup::Adult,
        PinChange::Remove,
    )?;

    // Two-step sign-in is asked for too, and a recovery code works.
    let person = server.browser(HOME)?;
    person.sign_in("anna", "their-password").await?;
    let begun = person
        .ask(
            "mutation{beginAuthenticator(currentPassword:\"their-password\")}",
            json!({}),
        )
        .await?;
    let setup = &begun["data"]["beginAuthenticator"];
    let now = volt_model::common::time::TimestampMs::now().0 / 1000;
    let confirm = "mutation($code:String!){confirmAuthenticator(currentPassword:\"their-password\",code:$code)}";
    let confirmed = person
        .ask(
            confirm,
            json!({ "code": totp(setup["secret"].as_str().context("secret")?, now) }),
        )
        .await?;
    assert_eq!(
        confirmed["data"]["confirmAuthenticator"], true,
        "{confirmed}"
    );
    let browser = server.browser(HOME)?;
    let trip = browser.trip().await?;
    assert_eq!(
        code(&browser.come_back(&trip, json!({})).await?),
        "TWO_FACTOR_REQUIRED"
    );
    assert_eq!(
        code(
            &browser
                .come_back(&trip, json!({ "twoFactorCode": "ABCD" }))
                .await?
        ),
        "TWO_FACTOR_INVALID"
    );
    let recovery = &setup["recoveryCodes"][0];
    assert!(
        browser
            .come_back(&trip, json!({ "twoFactorCode": recovery }))
            .await?["errors"]
            .is_null()
    );
    server
        .app
        .reset_authenticator_with_action(&ActionContext::system(), &system, id)?;

    // Home only means home only.
    let mut policy = server.app.user(&system, id)?.context("anna")?.policy;
    policy.remote_access_allowed = false;
    server.app.set_user_policy(&system, id, policy)?;
    assert_eq!(
        code(&server.browser(INTERNET)?.sign_on().await?),
        "UNAUTHENTICATED"
    );
    assert!(server.browser(HOME)?.sign_on().await?["errors"].is_null());

    // A temporary password has to be replaced first.
    server.app.reset_password_with_action(
        &ActionContext::system(),
        &system,
        id,
        "temporary-one",
        true,
    )?;
    assert_eq!(
        code(&server.browser(HOME)?.sign_on().await?),
        "PASSWORD_CHANGE_REQUIRED"
    );
    server
        .app
        .set_user_password(&system, id, "their-password")?;

    server.app.set_user_disabled(&system, id, true)?;
    assert_eq!(
        code(&server.browser(HOME)?.sign_on().await?),
        "UNAUTHENTICATED"
    );
});

on_each_database!(a_broken_provider_never_gets_in_the_owners_way, server, {
    let owner = server.owner().await?;
    let other_way = "{singleSignOn{name addresses}}";
    server.idp.behaviour.lock().broken = true;
    let refused = owner.ask(SAVE, server.setup(json!({}))).await?;
    assert!(
        message(&refused).contains("answered with an error (502)"),
        "{refused}"
    );
    assert!(owner.ask(SETTINGS, json!({})).await?["data"]["singleSignOnSettings"].is_null());

    server.idp.behaviour.lock().broken = false;
    server.turn_on(json!({ "newPeople": "ANYONE" })).await?;
    server.idp.behaviour.lock().broken = true;
    let visitor = server.browser(HOME)?;
    assert_eq!(
        visitor.ask(other_way, json!({})).await?["data"]["singleSignOn"]["name"],
        "Authentik"
    );
    let failed = visitor.ask(START, json!({ "address": ADDRESS })).await?;
    assert_eq!(code(&failed), "SINGLE_SIGN_ON_UNAVAILABLE");
    assert!(message(&failed).contains("VOLT password"), "{failed}");

    // The password still works, and so does switching the provider off or removing it.
    let owner = server.owner().await?;
    assert_eq!(owner.viewer().await?["username"], "owner");
    let off = owner
        .ask(SAVE, server.setup(json!({ "enabled": false })))
        .await?;
    assert_eq!(off["data"]["setSingleSignOn"], true, "{off}");
    assert!(visitor.ask(other_way, json!({})).await?["data"]["singleSignOn"].is_null());
    assert_eq!(
        owner.ask("mutation{removeSingleSignOn}", json!({})).await?["data"]["removeSingleSignOn"],
        true
    );

    // A wrong secret only shows up when somebody signs in, and says so.
    server.idp.behaviour.lock().broken = false;
    server.idp.is(anna());
    server
        .turn_on(json!({ "clientSecret": "wrong", "newPeople": "ANYONE" }))
        .await?;
    assert!(message(&visitor.sign_on().await?).contains("client secret"));
});

on_each_database!(only_the_owner_sets_it_up, server, {
    let system = server.app.system_actor();
    let id = server.add_person("admin")?;
    server
        .app
        .set_user_role(&system, id, AssignableRole::Admin)?;
    let admin = server.browser(HOME)?;
    admin.sign_in("admin", "their-password").await?;
    for (query, variables) in [
        (SAVE, server.setup(json!({}))),
        (SETTINGS, json!({})),
        ("mutation{removeSingleSignOn}", json!({})),
    ] {
        let refused = admin.ask(query, variables).await?;
        assert!(
            message(&refused).contains("Only the server owner"),
            "{refused}"
        );
    }
    let owner = server.owner().await?;
    let at_home = owner
        .ask(SAVE, server.setup(json!({ "allowHomeNetwork": false })))
        .await?;
    assert!(message(&at_home).contains("home network"), "{at_home}");
    let no_library = owner
        .ask(
            SAVE,
            server.setup(json!({ "newPeople": "ANYONE", "libraryIds": [] })),
        )
        .await?;
    assert!(
        message(&no_library).contains("at least one library"),
        "{no_library}"
    );
});

on_each_database!(details_may_come_from_the_user_info_page, server, {
    server
        .turn_on(json!({ "newPeople": "LISTED", "allowedEmails": ["anna@example.com"] }))
        .await?;
    server.idp.is(anna());
    server.idp.behaviour.lock().email_in_user_info_only = true;
    let browser = server.browser(HOME)?;
    let joined = browser.sign_on().await?;
    assert!(joined["errors"].is_null(), "{joined}");
    assert_eq!(browser.viewer().await?["username"], "anna");
});

fn totp(secret: &str, now: u64) -> String {
    use aws_lc_rs::hmac;
    let seed = data_encoding::BASE32_NOPAD
        .decode(secret.as_bytes())
        .unwrap();
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &seed);
    let digest = hmac::sign(&key, &(now / 30).to_be_bytes());
    let bytes = digest.as_ref();
    let offset = (bytes[19] & 15) as usize;
    let value = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", value % 1_000_000)
}
