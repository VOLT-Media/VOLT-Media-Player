use anyhow::Result;
use async_graphql::Request;
use serde_json::json;
use std::sync::Arc;
use volt_model::identity::access::{AssignableRole, Role};
use volt_server_api::{build_schema, context::RequestActor};
use volt_server_core::recommendations::{
    service::RecommendationService, store::RecommendationStore,
};
use volt_server_core::{
    App, AppConfig,
    authz::model::ActorContext,
    identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand},
};

fn sign_in(app: &App, username: &str) -> Result<ActorContext> {
    let session = app.sign_in(SignInCommand {
        username: username.into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: username.into(),
            name: "Recommendation test".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    app.authenticate_access_token(&session.access_token, false)
}

#[tokio::test(flavor = "multi_thread")]
async fn recommendation_api_authorization_validation_and_server_persistence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut config = AppConfig::default();
    config.database_path = dir.path().join("volt.sqlite3");
    config.search_data_dir = dir.path().join("search");
    let app = Arc::new(App::new(config.clone())?);
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    app.create_user(CreateUserCommand {
        username: "viewer".into(),
        display_name: "Viewer".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let owner = sign_in(&app, "owner")?;
    let viewer = sign_in(&app, "viewer")?;
    let schema = build_schema(app.clone());
    let query = "{ recommendations { } }"; // The JSON scalar intentionally has no field selection.
    assert!(!schema.execute(query).await.errors.is_empty());
    for query in [
        "{ recommendations }",
        "{ discoveryHome }",
        "{ discoveryNavigation }",
        "{ discoveryCategories }",
        "{ discoveryCategory(categoryId:\"drama\") }",
        "{ discoveryCatalog }",
        "{ recommendationInsights }",
        "mutation { recordRecommendationInteractions(events: []) }",
    ] {
        assert!(
            !schema
                .execute(Request::new(query).data(RequestActor {
                    actor: ActorContext::anonymous(false)
                }))
                .await
                .errors
                .is_empty()
        );
    }
    let request = |query: &str, actor: &ActorContext| {
        Request::new(query).data(RequestActor {
            actor: actor.clone(),
        })
    };
    let response = schema
        .execute(request("{ recommendations(input:{limit:12}) }", &owner))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    assert_eq!(
        response.data.into_json()?["recommendations"]["items"],
        json!([])
    );
    for query in [
        "{ discoveryHome(kind:\"garbage\") }",
        "{ discoveryCatalog(offset:1000001) }",
        "{ discoveryCategories(kind:\"invalid\") }",
        "{ discoveryCategory(categoryId:\"invented\") }",
        "{ discoveryCategory(categoryId:\"drama\",kind:\"invalid\") }",
        "{ discoveryCatalog(offset:-1) }",
        "{ recommendations(input:{limit:-1}) }",
        "{ recommendations(input:{limit:51}) }",
        "{ recommendations(input:{surface:\"invented\"}) }",
        "{ recommendations(input:{surface:\"because_you_watched\"}) }",
        "mutation { recordRecommendationInteractions(events:[{eventId:\"fake\",kind:\"playback_completed\"}]) }",
        "mutation { recordRecommendationInteractions(events:[{eventId:\"fake\",kind:\"impression\",position:0,itemRef:\"movie:missing\",requestId:\"fake\"}]) }",
    ] {
        assert!(
            !schema
                .execute(request(query, &owner))
                .await
                .errors
                .is_empty(),
            "accepted {query}"
        );
    }
    let discovery = schema.execute(request("{ discoveryHome discoveryNavigation discoveryCatalog discoveryCategories discoveryCategory(categoryId:\"drama\") }", &owner)).await;
    assert!(discovery.errors.is_empty(), "{:?}", discovery.errors);
    let discovery = discovery.data.into_json()?;
    assert_eq!(discovery["discoveryHome"]["shelves"], json!([]));
    assert_eq!(discovery["discoveryNavigation"], json!({"movies":0,"shows":0,"anime":0}));
    assert_eq!(discovery["discoveryCatalog"]["hasMore"], false);
    assert_eq!(discovery["discoveryCategories"], json!([]));
    assert_eq!(discovery["discoveryCategory"]["items"], json!([]));
    let registered = schema
        .execute(request(
            "mutation { registerRecommendationModel(model:{version:\"test-v2\",quality:0.4}) }",
            &owner,
        ))
        .await;
    assert!(registered.errors.is_empty(), "{:?}", registered.errors);
    assert!(
        !schema
            .execute(request(
                "mutation { registerRecommendationModel(model:{version:\"unauthorized\"}) }",
                &viewer
            ))
            .await
            .errors
            .is_empty()
    );
    let observed=schema.execute(request("mutation { recordRecommendationInteractions(events:[{eventId:\"query-1\",kind:\"search\",query:\"space adventure\"}]) }",&owner)).await;
    assert!(observed.errors.is_empty(), "{:?}", observed.errors);
    let service = RecommendationService::new(
        RecommendationStore::new(app.datastore().sqlite_services().unwrap().datastore()),
        config,
        Arc::new(volt_server_core::event_bus::EventBus::default()),
    );
    service.maintain()?;
    let own = schema
        .execute(request("{ recommendationInsights }", &owner))
        .await
        .data
        .into_json()?;
    let other = schema
        .execute(request("{ recommendationInsights }", &viewer))
        .await
        .data
        .into_json()?;
    assert!(
        own["recommendationInsights"]["profile"]["recent"]["semantic:space"]
            .as_f64()
            .unwrap()
            > 0.0
    );
    assert_eq!(
        other["recommendationInsights"]["profile"]["recent"],
        json!({})
    );
    let duplicate=schema.execute(request("mutation { recordRecommendationInteractions(events:[{eventId:\"query-1\",kind:\"search\",query:\"space adventure\"}]) }",&owner)).await.data.into_json()?;
    assert_eq!(duplicate["recordRecommendationInteractions"], 0);
    let compare = schema
        .execute(request(
            "{ compareRecommendationModels(left:\"adaptive-v1\",right:\"test-v2\") }",
            &owner,
        ))
        .await;
    assert!(compare.errors.is_empty(), "{:?}", compare.errors);
    let mut disabled = owner.clone();
    disabled.actor_disabled = true;
    disabled.role = Role::User;
    assert!(
        !schema
            .execute(request("{ recommendations }", &disabled))
            .await
            .errors
            .is_empty()
    );
    let mut revoked=owner.clone();revoked.session.as_mut().unwrap().revoked=true;
    let mut remote=owner.clone();remote.request_is_remote=true;remote.remote_access_allowed=false;
    for actor in [revoked,remote] {assert!(!schema.execute(request("{ recommendationInsights }",&actor)).await.errors.is_empty());}
    Ok(())
}
