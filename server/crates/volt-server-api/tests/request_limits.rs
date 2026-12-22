//! Requests that ask for too much are refused before they cost the server anything, on
//! every way in, and the requests that people really send are not.

mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use async_graphql::futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use volt_server_api::{RouterOptions, build_router_with};
use volt_server_core::App;

const REFUSED: &str = "too much at once";

/// What GraphQL tools send to read the schema (`getIntrospectionQuery` of graphql-js).
const INTROSPECTION: &str = r#"
query IntrospectionQuery {
  __schema {
    description
    queryType { name kind }
    mutationType { name kind }
    subscriptionType { name kind }
    types { ...FullType }
    directives {
      name
      description
      isRepeatable
      locations
      args(includeDeprecated: true) { ...InputValue }
    }
  }
}
fragment FullType on __Type {
  kind
  name
  description
  specifiedByURL
  fields(includeDeprecated: true) {
    name
    description
    args(includeDeprecated: true) { ...InputValue }
    type { ...TypeRef }
    isDeprecated
    deprecationReason
  }
  inputFields(includeDeprecated: true) { ...InputValue }
  interfaces { ...TypeRef }
  enumValues(includeDeprecated: true) { name description isDeprecated deprecationReason }
  possibleTypes { ...TypeRef }
}
fragment InputValue on __InputValue {
  name
  description
  type { ...TypeRef }
  defaultValue
  isDeprecated
  deprecationReason
}
fragment TypeRef on __Type {
  kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name
    ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name }
  } } } } } } } }
}
"#;

/// Requests that would use up the stack, the memory or the processor.
fn too_large() -> Vec<(&'static str, String)> {
    let nested = |levels: usize| format!("{}{}", "{a".repeat(levels), "}".repeat(levels));
    let mut multiplying = String::from("{ ...f0 }");
    let mut chain = String::from("{ __typename ...f0 }");
    for level in 0..60 {
        let next = level + 1;
        multiplying += &format!(" fragment f{level} on QueryRoot {{ ...f{next} ...f{next} }}");
    }
    multiplying += " fragment f60 on QueryRoot { __typename }";
    for level in 0..3_000 {
        chain += &format!(" fragment f{level} on QueryRoot {{ ...f{} }}", level + 1);
    }
    chain += " fragment f3000 on QueryRoot { __typename }";
    vec![
        ("200,000 levels", nested(200_000)),
        ("200,000 levels without an end", "{a".repeat(200_000)),
        ("200,000 lists", format!("{{ a(b: {}{}) }}", "[".repeat(200_000), "]".repeat(200_000))),
        ("200,000 objects", format!("{{ a(b: {}1{}) }}", "{c:".repeat(200_000), "}".repeat(200_000))),
        ("a level too many", nested(30)),
        ("fragments that multiply", multiplying),
        ("a long chain of fragments", chain),
        ("5,000 fields", format!("{{ viewer {{ {} }} }}", (0..5_000).map(|i| format!("f{i}: id ")).collect::<String>())),
        ("a million fields", format!("{{ {} }}", "a ".repeat(1_000_000))),
    ]
}

struct Server {
    address: SocketAddr,
    owner: String,
    client: String,
}

impl Server {
    async fn start(app: Arc<App>) -> Result<Self> {
        let owner = support::owner_access_token(&app, "owner-browser")?;
        let client = support::approved_client_token(&app)?;
        let router = build_router_with(app, RouterOptions::default())
            .into_make_service_with_connect_info::<SocketAddr>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self { address, owner, client })
    }

    async fn post(&self, query: &str) -> Result<Value> {
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .post(format!("http://{}/graphql", self.address))
            .header("x-volt-client", &self.client)
            .bearer_auth(&self.owner)
            .json(&json!({"query": query}))
            .send()
            .await?;
        let text = response.text().await?;
        // A refusal can be plain words.
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn socket(&self) -> Result<Socket> {
        let mut request = format!("ws://{}/graphql", self.address).into_client_request()?;
        let headers = request.headers_mut();
        headers.insert("x-volt-client", self.client.parse()?);
        headers.insert("authorization", format!("Bearer {}", self.owner).parse()?);
        headers.insert("sec-websocket-protocol", "graphql-transport-ws".parse()?);
        let (stream, _) = tokio_tungstenite::connect_async(request).await?;
        let mut socket = Socket { stream, asked: 0 };
        socket.send(json!({"type": "connection_init", "payload": {}})).await?;
        assert_eq!(socket.next().await?["type"], "connection_ack");
        Ok(socket)
    }
}

struct Socket {
    stream: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    asked: usize,
}

impl Socket {
    async fn send(&mut self, message: Value) -> Result<()> {
        Ok(self.stream.send(Message::Text(message.to_string().into())).await?)
    }

    async fn next(&mut self) -> Result<Value> {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(30), self.stream.next()).await?;
            if let Message::Text(text) = message.context("the socket closed")?? {
                return Ok(serde_json::from_str(&text)?);
            }
        }
    }

    /// The first answer to `query`, whatever it is.
    async fn ask(&mut self, query: &str) -> Result<Value> {
        self.asked += 1;
        let id = self.asked.to_string();
        self.send(json!({"type": "subscribe", "id": id, "payload": {"query": query}})).await?;
        loop {
            let message = self.next().await?;
            if message["id"] == id.as_str() && message["type"] != "complete" {
                return Ok(message["payload"].clone());
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_that_ask_for_too_much_are_refused_quickly() -> Result<()> {
    support::run_datastore_case(|config, _, _| async move {
        let server = Server::start(Arc::new(App::new(config)?)).await?;
        let mut socket = server.socket().await?;
        for (what, query) in too_large() {
            // The answer over HTTP, where a first check has its own words, and over a socket.
            let started = Instant::now();
            let answer = server.post(&query).await?.to_string();
            assert!(
                answer.contains(REFUSED) || answer.contains("selects too many fields"),
                "{what}: {answer}"
            );
            let answer = socket.ask(&query).await?.to_string();
            assert!(answer.contains(REFUSED), "{what}: {answer}");
            let took = started.elapsed();
            assert!(took < Duration::from_secs(5), "{what} took {took:?}");
        }
        // Both ways in still work, and so do the tools that read the schema.
        for query in ["{ viewer { username } }", INTROSPECTION] {
            for answer in [server.post(query).await?, socket.ask(query).await?] {
                assert!(answer["errors"].is_null(), "{}", answer["errors"]);
                assert!(answer["data"].is_object());
            }
        }
        let types = socket.ask(INTROSPECTION).await?;
        assert!(types["data"]["__schema"]["types"].as_array().map_or(0, Vec::len) > 100);
        Ok(())
    })
    .await
}
