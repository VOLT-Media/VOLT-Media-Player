mod support;

use anyhow::Result;
use async_graphql::{Request as GraphqlRequest, futures_util::StreamExt};
use axum::{
    body::{Body, to_bytes},
    extract::connect_info::MockConnectInfo,
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;
use volt_server_api::{
    build_router, build_schema,
    context::{RequestActor, RequestClient},
};
use volt_server_core::{App, AppConfig, clients::model::ClientAuthorizationRequestCommand};

async fn query(
    router: &axum::Router,
    client: &str,
    access: &str,
    ua: &str,
    query: &str,
) -> Result<Value> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/graphql")
                .header("content-type", "application/json")
                .header("x-volt-client", client)
                .header("authorization", format!("Bearer {access}"))
                .header("user-agent", ua)
                .body(Body::from(json!({"query":query}).to_string()))?,
        )
        .await?;
    Ok(serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX).await?,
    )?)
}

#[tokio::test(flavor = "multi_thread")]
async fn tv_owner_can_browse_but_cannot_read_or_change_server_settings() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.playback_hls_root_dir = temp.path().join("hls");
    config.smg_base_url = None;
    let assets = temp.path().join("web");
    for name in ["player", "admin"] {
        std::fs::create_dir_all(assets.join(name))?;
        std::fs::write(
            assets.join(name).join("index.html"),
            "<!doctype html><title>Volt fixture</title>",
        )?;
    }
    config.web_asset_dir = Some(assets);
    let app = Arc::new(App::new(config)?);
    let access = support::owner_access_token(&app, "owner-computer")?;
    let web_client = support::approved_client_token(&app)?;
    let tv = app.request_client_authorization_with_action(
        &app.system_action_context(),
        ClientAuthorizationRequestCommand {
            client_device_id: "television-install".into(),
            name: "Living room".into(),
            platform: "flutter_android_tv".into(),
            request_is_remote: false,
            request_is_local: true,
            remote_address: Some("127.0.0.1".into()),
            presented_token: None,
        },
    )?;
    let tv_token = tv.client_token.as_deref().unwrap();
    let router =
        build_router(app.clone()).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4200))));
    let allowed = query(
        &router,
        &web_client,
        &access,
        "Mozilla/5.0 Windows NT 10.0",
        "{ users { id } }",
    )
    .await?;
    assert!(allowed["errors"].is_null(), "{allowed}");
    assert_eq!(allowed["data"]["users"].as_array().unwrap().len(), 1);
    for (client, ua) in [
        (tv_token, "Dart/3.13"),
        (web_client.as_str(), "Mozilla/5.0 (SMART-TV; Tizen 6.5)"),
        (web_client.as_str(), "Mozilla/5.0 VIDAA/7.0"),
    ] {
        for document in [
            "{ alias: users { id } }",
            "query { ...AdminFields } fragment AdminFields on QueryRoot { users { id } }",
            "mutation { rotateJwtSigningKey }",
            "{ operationsDashboard { __typename } }",
        ] {
            let denied = query(&router, client, &access, ua, document).await?;
            assert_eq!(
                denied["errors"][0]["extensions"]["code"], "TV_ADMIN_DISABLED",
                "{denied}"
            );
            assert!(denied["data"].is_null());
        }
        let browse = query(
            &router,
            client,
            &access,
            ua,
            "{ viewer { id } currentDevice { id } playerHome { libraries { id } } clientInvalidationHistory { sequence scopes } }",
        )
        .await?;
        assert!(browse["errors"].is_null(), "{browse}");
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/admin/users")
                    .header("x-volt-client", client)
                    .header("user-agent", ua)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    // A mutation blocked above must not rotate the signing key or invalidate the owner.
    let actor = app.authenticate_access_token(&access, false)?;
    let schema = build_schema(app);
    let mut events = schema.execute_stream(
        GraphqlRequest::new("subscription { events { sequence } }")
            .data(RequestActor { actor })
            .data(RequestClient {
                client: Some(tv.client),
                ..Default::default()
            }),
    );
    let result = events.next().await.unwrap();
    assert_eq!(
        result.errors[0].extensions.as_ref().unwrap().get("code"),
        Some(&async_graphql::Value::from("TV_ADMIN_DISABLED"))
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn televisions_get_the_page_made_for_them() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.search_data_dir = temp.path().join("search");
    config.playback_hls_root_dir = temp.path().join("hls");
    config.smg_base_url = None;
    let assets = temp.path().join("web");
    for (file, content) in [
        ("player/index.html", "everyone's page"),
        ("player/tv.html", "television page"),
        ("player/volt-server.svg", "<svg/>"),
        ("admin/index.html", "admin page"),
    ] {
        let path = assets.join(file);
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, content)?;
    }
    config.web_asset_dir = Some(assets);
    let router = build_router(Arc::new(App::new(config)?))
        .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4200))));
    let samsung = "Mozilla/5.0 (SMART-TV; LINUX; Tizen 5.5) AppleWebKit/537.36 TV Safari/537.36";
    let lg = "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 Chrome/68.0.3440.106";
    let computer = "Mozilla/5.0 (Windows NT 10.0) Chrome/120.0.0.0";
    for (agent, path, expected) in [
        (samsung, "/player/?tv-app=tizen", "television page"),
        (lg, "/player/movies", "television page"),
        (computer, "/player/", "everyone's page"),
        // The apps look for this picture to recognise a Volt server.
        (samsung, "/player/volt-server.svg?t=1", "<svg/>"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("user-agent", agent)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        assert_eq!(String::from_utf8_lossy(&body), expected, "{agent} {path}");
    }
    Ok(())
}
