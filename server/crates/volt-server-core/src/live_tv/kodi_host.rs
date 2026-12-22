//! Launch the server-owned Python compatibility worker on demand.
use crate::AppConfig;
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{OnceLock, mpsc},
    time::Duration,
};

struct Host {
    process: Child,
    url: String,
}
static HOSTS: OnceLock<Mutex<HashMap<PathBuf, Host>>> = OnceLock::new();

macro_rules! host_file {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../plugins/kodi/runtime/",
                $name
            ))
            .as_slice(),
        )
    };
}

const FILES: &[(&str, &[u8])] = &[
    host_file!("host.py"),
    host_file!("runner.py"),
    host_file!("compat.py"),
    host_file!("menus.py"),
    host_file!("home_rows.py"),
    host_file!("live_channels.py"),
    host_file!("repositories.py"),
    host_file!("bridge.py"),
    host_file!("health.py"),
];

pub fn stop(database: &Path) {
    if let Some(mut host) = HOSTS.get().and_then(|hosts| hosts.lock().remove(database)) {
        drop(host.process.stdin.take());
        std::thread::spawn(move || {
            let _ = host.process.wait();
        });
    }
}

pub fn address(config: &AppConfig) -> Result<String> {
    let mut hosts = HOSTS.get_or_init(Default::default).lock();
    if let Some(host) = hosts.get_mut(&config.database_path) {
        if host.process.try_wait()?.is_none() {
            return Ok(host.url.clone());
        }
    }
    let root = config.database_path.with_extension("volt-plugins");
    std::fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
    let mut digest = blake3::Hasher::new();
    for (name, bytes) in FILES {
        digest.update(name.as_bytes());
        digest.update(bytes);
    }
    let code = root.join(digest.finalize().to_hex().as_str());
    if !code.is_dir() {
        let staging = root.join(uuid::Uuid::now_v7().to_string());
        std::fs::create_dir(&staging)?;
        for (name, bytes) in FILES {
            std::fs::write(staging.join(name), bytes)?;
        }
        if let Err(e) = std::fs::rename(&staging, &code) {
            if !code.is_dir() {
                return Err(e.into());
            }
        }
    }
    let executable = std::env::var_os("VOLT_PLUGIN_PYTHON").unwrap_or_else(|| {
        if cfg!(windows) {
            "python".into()
        } else {
            "python3".into()
        }
    });
    let ffmpeg = crate::media_runtime::process::resolve_tool_path(
        config,
        "ffmpeg",
        config.media_ffmpeg_path.as_deref(),
    )
    .path
    .unwrap_or_else(|| "ffmpeg".into());
    let mut command = Command::new(executable);
    // Plug-ins get OS and TLS configuration without inheriting Volt's API tokens
    // or database connection credentials from the server environment.
    command.env_clear().current_dir(&root);
    for key in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "LANG",
        "LC_ALL",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "REQUESTS_CA_BUNDLE",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args(["-I", "-B"])
        .arg(code.join("host.py"))
        .arg(&root)
        .arg(ffmpeg)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Install Python 3.10+ or set VOLT_PLUGIN_PYTHON to its executable")?;
    let out = child
        .stdout
        .take()
        .context("Plug-in worker has no control pipe")?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(out).read_line(&mut line).map(|_| line);
        let _ = tx.send(result);
    });
    let url = rx
        .recv_timeout(Duration::from_secs(10))
        .ok()
        .and_then(Result::ok)
        .and_then(|line| url::Url::parse(line.trim()).ok());
    let Some(url) = url.filter(|u| {
        u.scheme() == "http" && u.host_str() == Some("127.0.0.1") && u.port().is_some()
    }) else {
        let _ = child.kill();
        let _ = child.wait();
        bail!(
            "Volt could not start the Python plug-in host. Check VOLT_PLUGIN_PYTHON and server data-directory permissions"
        );
    };
    let url = url.to_string();
    hosts.insert(
        config.database_path.clone(),
        Host {
            process: child,
            url: url.clone(),
        },
    );
    Ok(url)
}
