use anyhow::{Context, Result};
use assert_cmd::Command;
use tempfile::tempdir;

fn command_for(database_url: &str, root: &std::path::Path) -> Result<Command> {
    let mut command = Command::cargo_bin("volt")?;
    command.env("VOLT_DB_URL", database_url);
    command.env("VOLT_SEARCH_DATA_DIR", root.join("search-data"));
    command.env("VOLT_PLAYBACK_HLS_ROOT_DIR", root.join("playback-hls"));
    Ok(command)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn create_media_file(root: &str, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let path = std::path::Path::new(root).join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

#[tokio::test]
async fn postgres_cli_entrypoint_smoke_from_env_url() -> Result<()> {
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL CLI smoke test; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let temp = tempdir()?;
    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_cli_test_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result = (|| -> Result<()> {
        let database_url = postgres_url_with_search_path(&raw_url, &schema)?;
        let db_stdout = String::from_utf8(
            command_for(&database_url, temp.path())?
                .args(["db"])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )?;
        assert!(db_stdout.contains("datastore_engine=postgres"));
        assert!(db_stdout.contains("datastore_source=VOLT_DB_URL"));

        command_for(&database_url, temp.path())?
            .args([
                "users",
                "bootstrap-owner",
                "--username",
                "owner",
                "--display-name",
                "Owner",
                "--password-stdin",
            ])
            .write_stdin("secret-password\n")
            .assert()
            .success();

        let users_stdout = String::from_utf8(
            command_for(&database_url, temp.path())?
                .args(["users", "list"])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )?;
        assert!(users_stdout.contains("owner"));
        assert!(users_stdout.contains("admin"));

        let movies_path = create_library_path(temp.path(), "movies")?;
        create_media_file(&movies_path, "Discovered Movie.mp4", b"video payload")?;
        let add_stdout = String::from_utf8(
            command_for(&database_url, temp.path())?
                .args(["library", "add", "--name", "Movies", "--path", &movies_path])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )?;
        let root_id = add_stdout
            .split_whitespace()
            .next()
            .expect("created root id")
            .to_string();

        let scan_stdout = String::from_utf8(
            command_for(&database_url, temp.path())?
                .args(["library", "scan", "--root-id", &root_id])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )?;
        let scan_parts: Vec<_> = scan_stdout.split_whitespace().collect();
        assert_eq!(scan_parts[0], root_id);
        assert_eq!(scan_parts[1], "1");

        let ingest_stdout = String::from_utf8(
            command_for(&database_url, temp.path())?
                .args(["library", "ingest", "--root-id", &root_id])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )?;
        assert!(ingest_stdout.contains("discovered"));
        assert!(ingest_stdout.contains("pending"));
        assert!(ingest_stdout.contains("Discovered Movie.mp4"));
        Ok(())
    })();

    let cleanup = sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema");
    admin_pool.close().await;

    cleanup?;
    result
}
