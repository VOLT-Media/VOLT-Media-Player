use anyhow::Result;
use assert_cmd::Command;
use sqlx::SqlitePool;
use tempfile::tempdir;

fn command_for(database_path: &std::path::Path) -> Result<Command> {
    let mut command = Command::cargo_bin("volt")?;
    command.env("VOLT_DATABASE_PATH", database_path);
    Ok(command)
}

fn run_sqlite_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(future)
}

async fn sqlite_pool(database_path: std::path::PathBuf) -> Result<SqlitePool> {
    let database_url = volt_server_core::persistence::sqlite::services::sqlite_url_with_create(
        &database_path.display().to_string(),
    );
    Ok(SqlitePool::connect(&database_url).await?)
}

fn set_event_times(database_path: &std::path::Path, occurred_at_ms: i64) -> Result<()> {
    let database_path = database_path.to_path_buf();
    run_sqlite_future(async move {
        let pool = sqlite_pool(database_path).await?;
        sqlx::query("update event_log set occurred_at_ms = ?")
            .bind(occurred_at_ms)
            .execute(&pool)
            .await?;
        sqlx::query("update audit_log set occurred_at_ms = ?")
            .bind(occurred_at_ms)
            .execute(&pool)
            .await?;
        pool.close().await;
        Ok(())
    })
}

fn event_topics(database_path: &std::path::Path) -> Result<Vec<String>> {
    let database_path = database_path.to_path_buf();
    run_sqlite_future(async move {
        let pool = sqlite_pool(database_path).await?;
        let topics = sqlx::query_scalar("select topic from event_log order by sequence asc")
            .fetch_all(&pool)
            .await?;
        pool.close().await;
        Ok(topics)
    })
}

fn event_topic_count(database_path: &std::path::Path, topic: &str) -> Result<u64> {
    let database_path = database_path.to_path_buf();
    let topic = topic.to_string();
    run_sqlite_future(async move {
        let pool = sqlite_pool(database_path).await?;
        let count: i64 = sqlx::query_scalar("select count(*) from event_log where topic = ?")
            .bind(topic)
            .fetch_one(&pool)
            .await?;
        pool.close().await;
        Ok(u64::try_from(count)?)
    })
}

#[test]
fn events_stats_and_prune_work() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    command_for(&database_path)?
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

    let stats_output = command_for(&database_path)?
        .args(["events", "stats"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stats_stdout = String::from_utf8(stats_output)?;
    assert!(stats_stdout.contains("retained_event_count="));
    assert!(stats_stdout.contains("next_live_sequence="));

    set_event_times(&database_path, 0)?;

    let prune_output = command_for(&database_path)?
        .args(["events", "prune", "--cutoff-ms", "1", "--batch-size", "1"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let prune_stdout = String::from_utf8(prune_output)?;
    assert!(prune_stdout.contains("cutoff_ms=1"));
    assert!(prune_stdout.contains("deleted_event_count=1"));

    let topics = event_topics(&database_path)?;
    assert_eq!(topics, vec!["operations.event_log_pruned".to_string()]);
    Ok(())
}

#[test]
fn non_server_cli_commands_do_not_start_background_pruning() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    command_for(&database_path)?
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

    set_event_times(&database_path, 0)?;

    command_for(&database_path)?.args(["db"]).assert().success();

    let prune_event_count = event_topic_count(&database_path, "operations.event_log_pruned")?;
    let old_event_count = event_topic_count(&database_path, "identity.user_bootstrapped")?;

    assert_eq!(prune_event_count, 0);
    assert_eq!(old_event_count, 1);
    Ok(())
}
