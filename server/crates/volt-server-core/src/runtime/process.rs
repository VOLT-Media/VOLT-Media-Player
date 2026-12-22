use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub struct ManagedProcessSpec {
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, String)>,
    pub current_dir: Option<PathBuf>,
}

#[derive(Debug)]
pub struct ManagedProcess {
    label: String,
    child: Child,
    stdout_task: Option<JoinHandle<()>>,
    stderr_task: Option<JoinHandle<()>>,
}

impl ManagedProcess {
    pub fn spawn(spec: ManagedProcessSpec) -> Result<Self> {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        // Request-scoped media workers must not survive a cancelled request.
        command.kill_on_drop(true);
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());
        if let Some(current_dir) = &spec.current_dir {
            command.current_dir(current_dir);
        }
        for (key, value) in &spec.env {
            command.env(key, value);
        }

        let mut child = command
            .spawn()
            .with_context(|| format!("failed to start {}", spec.program.display()))?;
        let stdout_task = child
            .stdout
            .take()
            .map(|stdout| tokio::spawn(log_pipe(spec.label.clone(), "stdout", stdout, false)));
        let stderr_task = child
            .stderr
            .take()
            .map(|stderr| tokio::spawn(log_pipe(spec.label.clone(), "stderr", stderr, true)));

        Ok(Self {
            label: spec.label,
            child,
            stdout_task,
            stderr_task,
        })
    }

    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }

    pub async fn try_wait(&mut self) -> Result<Option<std::process::ExitStatus>> {
        self.child
            .try_wait()
            .context("failed to poll child process")
    }

    pub async fn terminate(&mut self, grace_period: Duration) -> Result<()> {
        if self.try_wait().await?.is_some() {
            self.join_logs().await;
            return Ok(());
        }

        #[cfg(unix)]
        {
            if let Some(id) = self.child.id() {
                // Ask the child to exit cleanly first so embedded stores can flush.
                unsafe {
                    libc::kill(id as i32, libc::SIGTERM);
                }
            }
        }

        #[cfg(not(unix))]
        {
            self.child
                .kill()
                .await
                .context("failed to terminate child process")?;
        }

        let wait_result = tokio::time::timeout(grace_period, self.child.wait()).await;
        match wait_result {
            Ok(Ok(_)) => {
                self.join_logs().await;
                Ok(())
            }
            Ok(Err(error)) => Err(error).context("failed waiting for child process"),
            Err(_) => {
                warn!(
                    "{} did not exit cleanly before timeout; killing",
                    self.label
                );
                self.child
                    .kill()
                    .await
                    .context("failed to kill child process")?;
                let _ = self.child.wait().await;
                self.join_logs().await;
                Ok(())
            }
        }
    }

    async fn join_logs(&mut self) {
        if let Some(handle) = self.stdout_task.take() {
            let _ = handle.await;
        }
        if let Some(handle) = self.stderr_task.take() {
            let _ = handle.await;
        }
    }
}

async fn log_pipe<R>(label: String, stream_name: &str, reader: R, is_stderr: bool)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if label == "search.meili" && !line.to_ascii_lowercase().contains("error") {
            // The search engine writes its banner and everything else to stderr.
            debug!("{label} {stream_name}: {line}");
        } else if is_stderr {
            warn!("{label} {stream_name}: {line}");
        } else {
            info!("{label} {stream_name}: {line}");
        }
    }
}
