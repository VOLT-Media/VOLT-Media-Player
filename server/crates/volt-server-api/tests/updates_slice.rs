use std::sync::Arc;

use anyhow::Result;
use async_graphql::Request as GraphqlRequest;
use tempfile::tempdir;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::{App, AppConfig};

const STATUS: &str = "{ serverUpdateStatus { currentVersion available { version url } checksEnabled lastCheckedAtMs } }";
const DISABLE: &str = "mutation { setServerUpdateChecks(enabled: false) { checksEnabled } }";

#[tokio::test(flavor = "multi_thread")]
async fn update_status_and_settings_are_for_admins() -> Result<()> {
    let root = tempdir()?;
    let app = Arc::new(
        App::connect(AppConfig {
            database_path: root.path().join("volt.sqlite3"),
            search_data_dir: root.path().join("search"),
            search_enabled: false,
            ..Default::default()
        })
        .await?,
    );
    let schema = build_schema(app);
    let run = |query: &'static str, actor: ActorContext| {
        let schema = schema.clone();
        async move { schema.execute(GraphqlRequest::new(query).data(RequestActor { actor })).await }
    };

    for query in [STATUS, DISABLE, "mutation { checkForServerUpdates { checksEnabled } }"] {
        let denied = run(query, ActorContext::anonymous(false)).await;
        assert!(!denied.errors.is_empty(), "anonymous callers must not run {query}");
    }

    let status = run(STATUS, ActorContext::system()).await;
    assert!(status.errors.is_empty(), "{:?}", status.errors);
    let status = status.data.into_json()?["serverUpdateStatus"].clone();
    assert_eq!(status["currentVersion"], volt_server_core::updates::CURRENT_VERSION);
    assert_eq!(status["checksEnabled"], true);
    assert!(status["available"].is_null() && status["lastCheckedAtMs"].is_null());

    let changed = run(DISABLE, ActorContext::system()).await;
    assert!(changed.errors.is_empty(), "{:?}", changed.errors);
    let status = run(STATUS, ActorContext::system()).await.data.into_json()?;
    assert_eq!(status["serverUpdateStatus"]["checksEnabled"], false);
    Ok(())
}
