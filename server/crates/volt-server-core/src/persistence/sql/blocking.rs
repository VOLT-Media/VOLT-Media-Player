use std::future::Future;
use std::sync::OnceLock;
use std::sync::mpsc::{SyncSender, sync_channel};

use anyhow::{Result, anyhow};
use tokio::runtime::Runtime;

type SqlJob = Box<dyn FnOnce(&Runtime) + Send + 'static>;

fn sql_executor() -> Result<&'static SyncSender<SqlJob>> {
    static SQL_EXECUTOR: OnceLock<SyncSender<SqlJob>> = OnceLock::new();
    if let Some(sender) = SQL_EXECUTOR.get() {
        return Ok(sender);
    }

    let (sender, receiver) = sync_channel::<SqlJob>(1024);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_name("volt-sql-runtime")
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("volt-sql-runtime".to_string())
        .spawn(move || {
            while let Ok(job) = receiver.recv() {
                job(&runtime);
            }
        })?;
    Ok(SQL_EXECUTOR.get_or_init(|| sender))
}

pub(crate) fn wait_for_sql<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    let (result_sender, result_receiver) = sync_channel(1);
    sql_executor()?
        .send(Box::new(move |runtime| {
            let _ = result_sender.send(runtime.block_on(future));
        }))
        .map_err(|_| anyhow!("sql runtime thread stopped"))?;
    result_receiver
        .recv()
        .map_err(|_| anyhow!("sql runtime thread stopped"))?
}
