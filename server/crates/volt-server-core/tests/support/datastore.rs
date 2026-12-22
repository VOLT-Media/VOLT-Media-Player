//! One runtime for every datastore call a test makes. A PostgreSQL pool belongs to
//! the runtime that opened its connections, so a new runtime per call would leave
//! the pool with dead connections and time out.
use std::{future::Future, sync::LazyLock};

use anyhow::{Result, anyhow};

static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("volt-test-datastore")
        .enable_all()
        .build()
        .expect("start the test datastore runtime")
});

pub fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    std::thread::spawn(move || RUNTIME.block_on(future))
        .join()
        .map_err(|_| anyhow!("test datastore thread panicked"))?
}
