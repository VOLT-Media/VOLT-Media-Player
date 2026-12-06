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

fn event_count(database_path: &std::path::Path) -> Result<u64> {
    let database_path = database_path.to_path_buf();
    run_sqlite_future(async move {
        let pool = sqlite_pool(database_path).await?;
        let count: i64 = sqlx::query_scalar("select count(*) from event_log")
            .fetch_one(&pool)
            .await?;
        pool.close().await;
        Ok(u64::try_from(count)?)
    })
}

#[test]
fn audit_list_and_deprecated_prune_alias_work() -> Result<()> {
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

    let list_output = command_for(&database_path)?
        .args(["audit", "list", "--limit", "10"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8(list_output)?;
    assert!(stdout.contains("bootstrap_owner"));
    assert!(stdout.contains("identity.user_bootstrapped"));

    set_event_times(&database_path, 0)?;

    let prune_output = command_for(&database_path)?
        .args(["audit", "prune", "--cutoff-ms", &u64::MAX.to_string()])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(String::from_utf8(prune_output.stderr)?.contains("deprecated"));

    let pruned_output = command_for(&database_path)?
        .args(["audit", "list", "--limit", "10"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let pruned_stdout = String::from_utf8(pruned_output)?;
    assert!(pruned_stdout.contains("prune_event_log"));
    assert!(!pruned_stdout.contains("bootstrap_owner"));

    assert!(event_count(&database_path)? > 0);
    Ok(())
}
