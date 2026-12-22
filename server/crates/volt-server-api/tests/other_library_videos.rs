use std::sync::Arc;

use anyhow::Result;
use async_graphql::{Request, Variables};
use serde_json::{Value, json};
use volt_server_api::{VoltSchema, build_schema, context::RequestActor};
use volt_server_core::{App, AppConfig, authz::model::ActorContext};

async fn graphql(
    schema: &VoltSchema,
    actor: &ActorContext,
    document: &str,
    variables: Value,
) -> async_graphql::Response {
    schema
        .execute(
            Request::new(document)
                .variables(Variables::from_json(variables))
                .data(RequestActor {
                    actor: actor.clone(),
                }),
        )
        .await
}

fn data(response: async_graphql::Response) -> Result<Value> {
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    Ok(response.data.into_json()?)
}

#[tokio::test(flavor = "multi_thread")]
async fn other_library_youtube_links_are_scoped_and_cascade_on_library_removal() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let config = AppConfig {
        search_enabled: false,
        datastore_url: None,
        smg_base_url: None,
        search_data_dir: temp.path().join("search"),
        database_path: temp.path().join("volt.sqlite3"),
        playback_hls_root_dir: temp.path().join("hls"),
        subtitle_artifacts_dir: temp.path().join("subtitles"),
        trickplay_artifacts_dir: temp.path().join("trickplay"),
        ..AppConfig::default()
    };
    let app = Arc::new(App::new(config.clone())?);
    let schema = build_schema(app.clone());
    let admin = app.system_actor();
    let anonymous = ActorContext::anonymous(false);
    let create = "mutation ($input: AddLibraryRootInput!) { addLibraryRoot(input: $input) { id } }";
    let mut roots = Vec::new();
    for (name, kind) in [
        ("Videos", "youtube"),
        ("Movies", "movies"),
        ("Legacy", "other"),
    ] {
        let path = temp.path().join(name);
        std::fs::create_dir(&path)?;
        let payload = data(
            graphql(
                &schema,
                &admin,
                create,
                json!({
                    "input": { "name": name, "path": path, "collectionType": kind }
                }),
            )
            .await,
        )?;
        roots.push(payload["addLibraryRoot"]["id"].as_str().unwrap().to_owned());
    }
    let add = "mutation ($id: String!, $url: String!) {
        addLibraryYoutubeVideo(rootId: $id, title: \"Example\", url: $url) { id url }
    }";
    let video = json!({"id": roots[0], "url": "https://youtu.be/dQw4w9WgXcQ?t=12" });
    let movie_video = json!({"id": roots[1], "url": "https://youtu.be/dQw4w9WgXcQ" });
    let offsite = json!({"id": roots[0], "url": "https://example.com/watch?v=dQw4w9WgXcQ" });
    for (actor, input) in [
        (&anonymous, video.clone()),
        (&admin, movie_video),
        (&admin, offsite),
    ] {
        assert!(!graphql(&schema, actor, add, input).await.errors.is_empty());
    }
    assert_eq!(
        data(graphql(&schema, &admin, add, video.clone()).await)?["addLibraryYoutubeVideo"],
        json!({
            "id": "dQw4w9WgXcQ", "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        })
    );
    assert!(
        !graphql(&schema, &admin, add, video.clone())
            .await
            .errors
            .is_empty()
    );

    let list = "query ($id: String!) { libraryExternalVideos(rootId: $id) { id title } }";
    let library = json!({"id": roots[0]});
    assert_eq!(
        data(graphql(&schema, &anonymous, list, library.clone()).await)?["libraryExternalVideos"],
        json!([])
    );
    assert_eq!(
        data(graphql(&schema, &admin, list, library).await)?["libraryExternalVideos"],
        json!([
            {"id":"dQw4w9WgXcQ","title":"Example"}
        ])
    );

    let player_query = "query { playerLibrary(slug: \"videos\") { externalVideos { id title } } }";
    assert_eq!(
        data(graphql(&schema, &admin, player_query, json!({})).await)?["playerLibrary"]["externalVideos"],
        json!([{"id": "dQw4w9WgXcQ", "title": "Example"}])
    );

    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    sqlx::query(
        "INSERT INTO library_external_videos (library_root_id, video_id, title) VALUES (?, ?, ?)",
    )
    .bind(&roots[2])
    .bind("M7lc1UVf-VE")
    .bind("Old link")
    .execute(&pool)
    .await?;
    let all_fields = "query ($id: String!) { libraryExternalVideos(rootId: $id) { id title thumbnailUrl channel } }";
    let saved = data(graphql(&schema, &admin, all_fields, json!({"id": roots[0]})).await)?;
    drop(pool);
    drop(schema);
    drop(app);
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    let admin = app.system_actor();
    assert_eq!(
        data(graphql(&schema, &admin, all_fields, json!({"id": roots[0]})).await)?,
        saved
    );
    assert_eq!(
        data(graphql(&schema, &admin, all_fields, json!({"id": roots[2]})).await)?["libraryExternalVideos"],
        json!([{"id": "M7lc1UVf-VE", "title": "Old link", "channel": null, "thumbnailUrl": "https://i.ytimg.com/vi/M7lc1UVf-VE/hqdefault.jpg"}])
    );

    let remove = "mutation ($id: String!) {
        removeLibraryYoutubeVideo(rootId: $id, videoId: \"dQw4w9WgXcQ\")
    }";
    let library = json!({"id": roots[0]});
    assert!(
        !graphql(&schema, &anonymous, remove, library.clone())
            .await
            .errors
            .is_empty()
    );
    assert_eq!(
        data(graphql(&schema, &admin, remove, library).await)?["removeLibraryYoutubeVideo"],
        true
    );
    data(graphql(&schema, &admin, add, video).await)?;
    data(
        graphql(
            &schema,
            &admin,
            "mutation { removeLibraryRoot(input: { name: \"Videos\" }) { id } }",
            json!({}),
        )
        .await,
    )?;
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM library_external_videos WHERE library_root_id = ?",
    )
    .bind(&roots[0])
    .fetch_one(&pool)
    .await?;
    assert_eq!(count, 0);
    Ok(())
}
