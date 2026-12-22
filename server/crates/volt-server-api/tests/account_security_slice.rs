//! Everyone manages their own PIN and two-step verification; administrators can only
//! turn two-step verification off again for people who are stuck.

use std::sync::Arc;

use anyhow::Result;
use async_graphql::{Request, Variables};
use serde_json::{Value, json};
use volt_model::common::time::TimestampMs;
use volt_model::identity::access::AssignableRole;
use volt_server_api::{build_schema, context::RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::identity::profile::{AgeGroup, PinChange};
use volt_server_core::{App, AppConfig, audit::model::ActionContext};

const PASSWORD: &str = "test-password";
const SET_PIN: &str = "mutation($currentPassword:String!,$newPin:String){setMyPin(currentPassword:$currentPassword,newPin:$newPin){ageGroup pinEnabled}}";
const BEGIN: &str =
    "mutation($currentPassword:String!){beginAuthenticator(currentPassword:$currentPassword)}";
const CONFIRM: &str = "mutation($currentPassword:String!,$code:String!){confirmAuthenticator(currentPassword:$currentPassword,code:$code)}";
const DISABLE: &str = "mutation($currentPassword:String!,$code:String!){disableAuthenticator(currentPassword:$currentPassword,code:$code)}";
const RESET: &str = "mutation($userId:String!){resetAuthenticator(userId:$userId)}";

struct Fixture {
    app: Arc<App>,
    _root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = root.path().join("volt.sqlite3");
        config.search_data_dir = root.path().join("search-data");
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Owner", PASSWORD)?;
        for (name, role) in [
            ("admin", AssignableRole::Admin),
            ("sam", AssignableRole::User),
            ("alex", AssignableRole::User),
        ] {
            app.create_user(CreateUserCommand {
                username: name.into(),
                display_name: name.into(),
                password: PASSWORD.into(),
                role,
            })?;
        }
        Ok(Self { app, _root: root })
    }

    fn sign_in(&self, username: &str, device: &str) -> Result<ActorContext> {
        let session = self.app.sign_in(SignInCommand {
            username: username.into(),
            password: PASSWORD.into(),
            device: DeviceRegistration {
                client_device_id: device.into(),
                name: device.into(),
                platform: "web".into(),
            },
            request_is_remote: false,
        })?;
        self.app
            .authenticate_access_token(&session.access_token, false)
    }

    /// The data on success, or the first error message.
    async fn run(
        &self,
        actor: &ActorContext,
        query: &str,
        variables: Value,
    ) -> Result<Value, String> {
        let response = build_schema(self.app.clone())
            .execute(
                Request::new(query)
                    .variables(Variables::from_json(variables))
                    .data(RequestActor {
                        actor: actor.clone(),
                    }),
            )
            .await;
        match response.errors.first() {
            Some(error) => Err(error.message.clone()),
            None => Ok(response.data.into_json().expect("json data")),
        }
    }

    /// Turns two-step verification on and returns the recovery codes.
    async fn enable_two_step(&self, actor: &ActorContext) -> Result<Vec<String>> {
        let setup = self
            .run(actor, BEGIN, json!({ "currentPassword": PASSWORD }))
            .await
            .map_err(anyhow::Error::msg)?["beginAuthenticator"]
            .clone();
        let code = current_code(setup["secret"].as_str().expect("secret"))?;
        self.run(
            actor,
            CONFIRM,
            json!({ "currentPassword": PASSWORD, "code": code }),
        )
        .await
        .map_err(anyhow::Error::msg)?;
        Ok(serde_json::from_value(setup["recoveryCodes"].clone())?)
    }
}

fn current_code(secret: &str) -> Result<String> {
    use aws_lc_rs::hmac;
    let seed = data_encoding::BASE32_NOPAD.decode(secret.as_bytes())?;
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &seed);
    let step = TimestampMs::now().0 / 30_000;
    let mac = hmac::sign(&key, &step.to_be_bytes());
    let offset = (mac.as_ref()[19] & 15) as usize;
    let bytes: [u8; 4] = mac.as_ref()[offset..offset + 4].try_into()?;
    Ok(format!(
        "{:06}",
        (u32::from_be_bytes(bytes) & 0x7fff_ffff) % 1_000_000
    ))
}

fn id(actor: &ActorContext) -> String {
    actor.user_id().expect("signed in").to_string()
}

#[tokio::test]
async fn members_set_and_remove_their_own_pin_but_not_their_age_limit() -> Result<()> {
    let server = Fixture::new()?;
    let phone = server.sign_in("sam", "phone")?;
    let laptop = server.sign_in("sam", "laptop")?;
    server.app.set_account_profile_with_action(
        &ActionContext::system(),
        &server.app.system_actor(),
        phone.user_id().expect("sam"),
        AgeGroup::Kid,
        PinChange::Keep,
    )?;
    let set = |password: &str, pin: Option<&str>| json!({ "currentPassword": password, "newPin": pin });

    let wrong = server.run(&phone, SET_PIN, set("nope", Some("2468"))).await;
    assert_eq!(wrong, Err("Invalid current password.".into()));
    let short = server.run(&phone, SET_PIN, set(PASSWORD, Some("12"))).await;
    assert_eq!(short, Err("Choose a PIN with 4 to 6 digits.".into()));
    let anonymous = server
        .run(
            &ActorContext::anonymous(false),
            SET_PIN,
            set(PASSWORD, Some("2468")),
        )
        .await;
    assert!(anonymous.is_err());

    let saved = server
        .run(&phone, SET_PIN, set(PASSWORD, Some("2468")))
        .await;
    assert_eq!(
        saved,
        Ok(json!({ "setMyPin": { "ageGroup": "KID", "pinEnabled": true } }))
    );
    // The device it was set on stays open; the other one is locked until it has the PIN,
    // so it can't be used to take the PIN off again.
    let locked = server.run(&laptop, SET_PIN, set(PASSWORD, None)).await;
    assert_eq!(locked, Err("Enter your account PIN to continue.".into()));
    let removed = server.run(&phone, SET_PIN, set(PASSWORD, None)).await;
    assert_eq!(
        removed,
        Ok(json!({ "setMyPin": { "ageGroup": "KID", "pinEnabled": false } }))
    );
    Ok(())
}

#[tokio::test]
async fn members_turn_two_step_on_and_off_and_an_administrator_can_reset_it() -> Result<()> {
    const STATUS: &str = "{users{username twoStepEnabled}}";
    let server = Fixture::new()?;
    let sam = server.sign_in("sam", "phone")?;
    let alex = server.sign_in("alex", "phone-2")?;
    let admin = server.sign_in("admin", "desk")?;
    let codes = server.enable_two_step(&sam).await?;
    assert!(server.sign_in("sam", "new-phone").is_err());
    assert!(server.sign_in("alex", "new-phone").is_ok());

    let status = server.run(&admin, STATUS, json!({})).await.expect("users");
    let enabled: Vec<_> = status["users"]
        .as_array()
        .expect("users")
        .iter()
        .filter(|user| user["twoStepEnabled"] == true)
        .map(|user| user["username"].clone())
        .collect();
    assert_eq!(enabled, ["sam"]);

    let off = json!({ "currentPassword": PASSWORD, "code": codes[0] });
    assert!(server.run(&alex, DISABLE, off.clone()).await.is_err());
    server.run(&sam, DISABLE, off).await.expect("turned off");
    assert!(server.sign_in("sam", "new-phone").is_ok());

    server.enable_two_step(&sam).await?;
    let reset = json!({ "userId": id(&sam) });
    assert!(server.run(&alex, RESET, reset.clone()).await.is_err());
    assert_eq!(
        server.run(&admin, RESET, reset.clone()).await,
        Ok(json!({ "resetAuthenticator": true }))
    );
    assert!(server.sign_in("sam", "new-phone").is_ok());
    assert_eq!(
        server.run(&admin, RESET, reset).await,
        Ok(json!({ "resetAuthenticator": false }))
    );
    Ok(())
}

#[tokio::test]
async fn nobody_can_reset_the_owners_two_step_or_skip_their_own() -> Result<()> {
    let server = Fixture::new()?;
    let owner = server.sign_in("owner", "desk")?;
    let admin = server.sign_in("admin", "desk-2")?;
    server.enable_two_step(&owner).await?;
    server.enable_two_step(&admin).await?;
    for (actor, target) in [(&admin, &owner), (&admin, &admin), (&owner, &owner)] {
        let refused = server
            .run(actor, RESET, json!({ "userId": id(target) }))
            .await;
        assert!(refused.is_err());
    }
    assert!(server.sign_in("owner", "elsewhere").is_err());
    assert_eq!(
        server
            .run(&owner, RESET, json!({ "userId": id(&admin) }))
            .await,
        Ok(json!({ "resetAuthenticator": true }))
    );
    Ok(())
}

#[tokio::test]
async fn a_borrowed_session_cannot_keep_guessing_the_password() -> Result<()> {
    let server = Fixture::new()?;
    let sam = server.sign_in("sam", "phone")?;
    for _ in 0..10 {
        let wrong = server
            .run(&sam, BEGIN, json!({ "currentPassword": "guess" }))
            .await;
        assert_eq!(wrong, Err("Invalid current password.".into()));
    }
    let limited = server
        .run(
            &sam,
            SET_PIN,
            json!({ "currentPassword": PASSWORD, "newPin": "2468" }),
        )
        .await;
    assert_eq!(
        limited,
        Err("Too many wrong passwords. Try again in a minute.".into())
    );
    Ok(())
}
