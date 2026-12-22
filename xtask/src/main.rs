mod licenses;

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const MEDIA_FIXTURE_BUNDLE_MAX_BYTES: u64 = 3 * 1024 * 1024;

#[derive(Debug, Parser)]
#[command(name = "xtask")]
#[command(about = "Volt workspace automation")]
struct Cli {
    #[command(subcommand)]
    command: TaskCommand,
}

#[derive(Debug, Subcommand)]
enum TaskCommand {
    Fmt,
    Check(CheckArgs),
    Dev,
    /// Write THIRD-PARTY-NOTICES.txt for the server and web apps.
    Licenses(LicensesArgs),
    MediaFixtures(MediaFixturesArgs),
    Release(ReleaseArgs),
    Serve(ForwardArgs),
    Setup,
    Web(WebArgs),
    Native(NativeArgs),
    Tools(ToolsArgs),
}

#[derive(Debug, Clone, Args)]
struct CheckArgs {
    #[arg(long)]
    all_targets: bool,
}

#[derive(Debug, Clone, Args)]
struct ReleaseArgs {
    #[arg(long)]
    skip_checks: bool,
    /// Build without an embedded SMG registration secret. Such a build can serve
    /// databases that already enrolled, but a fresh database can never enroll.
    #[arg(long)]
    allow_missing_smg_secret: bool,
}

#[derive(Debug, Clone, Args)]
struct MediaFixturesArgs {
    #[command(subcommand)]
    command: MediaFixturesCommand,
}

#[derive(Debug, Clone, Subcommand)]
enum MediaFixturesCommand {
    Verify,
}

#[derive(Debug, Clone, Args)]
struct LicensesArgs {
    #[arg(long, default_value = "resources/web")]
    output_dir: PathBuf,
}

#[derive(Debug, Clone, Args)]
struct ForwardArgs {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<OsString>,
}

#[derive(Debug, Clone, Args)]
struct WebArgs {
    #[command(subcommand)]
    command: WebCommand,
}

#[derive(Debug, Clone, Subcommand)]
enum WebCommand {
    Build,
    SmokeFirstTranscode,
}

#[derive(Debug, Clone, Args)]
struct NativeArgs {
    #[command(subcommand)]
    command: NativeCommand,
}

#[derive(Debug, Clone, Subcommand)]
enum NativeCommand {
    Build,
}

#[derive(Debug, Clone, Args)]
struct ToolsArgs {
    #[command(subcommand)]
    command: ToolsCommand,
}

#[derive(Debug, Clone, Subcommand)]
enum ToolsCommand {
    InstallMeili,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let workspace_root = workspace_root()?;

    match cli.command {
        TaskCommand::Fmt => fmt(&workspace_root),
        TaskCommand::Check(args) => check(&workspace_root, args),
        TaskCommand::Dev => dev(&workspace_root),
        TaskCommand::Licenses(args) => licenses::write_notices(&workspace_root, &[args.output_dir]),
        TaskCommand::MediaFixtures(args) => media_fixtures(&workspace_root, args),
        TaskCommand::Release(args) => release(&workspace_root, args),
        TaskCommand::Serve(args) => serve(&workspace_root, args),
        TaskCommand::Setup => setup(&workspace_root),
        TaskCommand::Web(args) => web(&workspace_root, args),
        TaskCommand::Native(args) => native(&workspace_root, args),
        TaskCommand::Tools(args) => tools(&workspace_root, args),
    }
}

fn workspace_root() -> Result<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .context("xtask must live directly under the workspace root")
}

fn dev(workspace_root: &Path) -> Result<()> {
    fmt(workspace_root)?;
    check(workspace_root, CheckArgs { all_targets: false })
}

const SMG_SECRET_ENV: &str = "VOLT_SMG_REGISTRATION_SECRET";
const TMDB_KEY_ENV: &str = "VOLT_TMDB_API_KEY";

fn release(workspace_root: &Path, args: ReleaseArgs) -> Result<()> {
    // Resolve the secret first so a release never silently ships without it.
    let smg_secret = release_smg_secret(args.allow_missing_smg_secret)?;
    if !args.skip_checks {
        dev(workspace_root)?;
    }
    verify_media_fixtures(workspace_root)?;
    build_web_bundle(workspace_root)?;
    build_native_binding(workspace_root)?;

    let mut command = cargo(workspace_root);
    command
        .arg("build")
        .arg("--release")
        .arg("--package")
        .arg("volt");
    if let Some(secret) = smg_secret {
        command.env(SMG_SECRET_ENV, secret);
    }
    match release_value(TMDB_KEY_ENV, "tmdb-api-key")? {
        Some(key) => {
            println!("embedding the TMDB key in this release build");
            command.env(TMDB_KEY_ENV, key);
        }
        None => println!(
            "warning: building without a TMDB key; owners have to enter their own to use TMDB"
        ),
    }
    command.status_ok("cargo build --release --package volt")
}

/// The per-user file a release value is read from, kept outside the repo.
fn release_value_file(file_name: &str) -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(|home| PathBuf::from(home).join(".volt").join(file_name))
}

/// A value baked into release builds: the environment variable, else the file.
fn release_value(variable: &str, file_name: &str) -> Result<Option<String>> {
    let clean = |value: String| Some(value.trim().to_string()).filter(|value| !value.is_empty());
    if let Some(value) = std::env::var(variable).ok().and_then(clean) {
        return Ok(Some(value));
    }
    match release_value_file(file_name) {
        Some(path) if path.is_file() => Ok(clean(
            fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?,
        )),
        _ => Ok(None),
    }
}

/// The SMG registration secret baked into release builds.
fn release_smg_secret(allow_missing: bool) -> Result<Option<String>> {
    const FILE: &str = "smg-registration-secret";
    match release_value(SMG_SECRET_ENV, FILE)? {
        Some(secret) => {
            println!("embedding the SMG registration secret in this release build");
            Ok(Some(secret))
        }
        None if allow_missing => {
            println!(
                "warning: building without an SMG registration secret; fresh databases cannot enroll with SMG"
            );
            Ok(None)
        }
        None => bail!(
            "no SMG registration secret: set {SMG_SECRET_ENV} or put it in {}, or pass --allow-missing-smg-secret to build without one",
            release_value_file(FILE)
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "~/.volt/smg-registration-secret".to_string())
        ),
    }
}

fn serve(workspace_root: &Path, args: ForwardArgs) -> Result<()> {
    let mut command = cargo(workspace_root);
    command.arg("run").arg("--package").arg("volt").arg("--");
    if args.args.is_empty() {
        command.arg("serve");
    } else {
        command.args(args.args);
    }

    command.status_ok("cargo run --package volt -- ...")
}

fn setup(workspace_root: &Path) -> Result<()> {
    install_meili(workspace_root)?;
    build_web_bundle(workspace_root)?;
    println!("setup complete; start the server with `cargo xtask serve`");
    Ok(())
}

fn ensure_wasm_pack(workspace_root: &Path) -> Result<()> {
    let installed = Command::new("wasm-pack")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if installed {
        return Ok(());
    }

    cargo(workspace_root)
        .arg("install")
        .arg("wasm-pack")
        .arg("--locked")
        .status_ok("cargo install wasm-pack --locked")
}

fn web(workspace_root: &Path, args: WebArgs) -> Result<()> {
    match args.command {
        WebCommand::Build => build_web_bundle(workspace_root),
        WebCommand::SmokeFirstTranscode => smoke_first_transcoded_movie(workspace_root),
    }
}

fn native(workspace_root: &Path, args: NativeArgs) -> Result<()> {
    match args.command {
        NativeCommand::Build => build_native_binding(workspace_root),
    }
}

fn media_fixtures(workspace_root: &Path, args: MediaFixturesArgs) -> Result<()> {
    match args.command {
        MediaFixturesCommand::Verify => verify_media_fixtures(workspace_root),
    }
}

fn fmt(workspace_root: &Path) -> Result<()> {
    cargo(workspace_root)
        .arg("fmt")
        .arg("--all")
        .status_ok("cargo fmt --all")
}

fn check(workspace_root: &Path, args: CheckArgs) -> Result<()> {
    let mut command = cargo(workspace_root);
    command.arg("check").arg("--workspace");
    if args.all_targets {
        command.arg("--all-targets");
    }

    command.status_ok("cargo check --workspace")
}

fn tools(workspace_root: &Path, args: ToolsArgs) -> Result<()> {
    match args.command {
        ToolsCommand::InstallMeili => install_meili(workspace_root),
    }
}

fn build_native_binding(workspace_root: &Path) -> Result<()> {
    cargo(workspace_root)
        .arg("build")
        .arg("--release")
        .arg("--package")
        .arg("volt-client-native")
        .status_ok("cargo build --release --package volt-client-native")?;
    println!("built Volt native client binding into target/release");
    Ok(())
}

fn build_web_bundle(workspace_root: &Path) -> Result<()> {
    ensure_wasm_pack(workspace_root)?;
    let player_app_dir = workspace_root.join("client").join("apps").join("web");
    let admin_app_dir = workspace_root
        .join("client")
        .join("apps")
        .join("server-web");

    build_named_web_bundle(
        &player_app_dir,
        workspace_root.join("resources").join("web").join("player"),
        "player",
    )?;
    build_named_web_bundle(
        &admin_app_dir,
        workspace_root.join("resources").join("web").join("admin"),
        "admin",
    )?;
    // Shipped at the root for packages, and in the admin app for its About page.
    let web_root = workspace_root.join("resources").join("web");
    licenses::write_notices(workspace_root, &[web_root.clone(), web_root.join("admin")])?;

    println!(
        "built Volt web bundles into {}",
        workspace_root.join("resources").join("web").display()
    );
    Ok(())
}

fn build_named_web_bundle(app_dir: &Path, output_dir: PathBuf, label: &str) -> Result<()> {
    if !app_dir.join("node_modules").is_dir() {
        npm(app_dir)
            .arg("ci")
            .status_ok(&format!("npm ci ({label})"))?;
    }

    npm(app_dir)
        .arg("run")
        .arg("build")
        .status_ok(&format!("npm run build ({label})"))?;

    let dist_dir = app_dir.join("dist");
    if !dist_dir.is_dir() {
        bail!(
            "{label} web build completed but did not produce {}",
            dist_dir.display()
        );
    }

    if output_dir.exists() {
        fs::remove_dir_all(&output_dir)
            .with_context(|| format!("failed to remove {}", output_dir.display()))?;
    }
    fs::create_dir_all(&output_dir)
        .with_context(|| format!("failed to create {}", output_dir.display()))?;
    copy_directory_contents(&dist_dir, &output_dir)?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
struct MediaFixtureManifest {
    schema_version: u32,
    bundle_version: String,
    bundle_digest: String,
    fixtures: Vec<MediaFixtureManifestEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
struct MediaFixtureManifestEntry {
    key: String,
    relative_path: String,
    codec: String,
    profile: String,
    bit_depth: u32,
    container: String,
    duration_ms: u64,
    width: u32,
    height: u32,
    file_size_bytes: u64,
    sha256: String,
    audio_codec: Option<String>,
}

fn verify_media_fixtures(workspace_root: &Path) -> Result<()> {
    let fixture_root = workspace_root.join("resources").join("media-fixtures");
    let manifest_path = fixture_root.join("manifest.json");
    let manifest_text = fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let manifest: MediaFixtureManifest = serde_json::from_str(&manifest_text)
        .with_context(|| format!("failed to parse {}", manifest_path.display()))?;

    let mut total_size_bytes = 0_u64;
    for fixture in &manifest.fixtures {
        let path = fixture_root.join(&fixture.relative_path);
        let bytes =
            fs::read(&path).with_context(|| format!("failed to read {}", path.display()))?;
        let actual_size =
            u64::try_from(bytes.len()).context("fixture file size does not fit into u64")?;
        if actual_size != fixture.file_size_bytes {
            bail!(
                "fixture {} expected {} bytes but found {} at {}",
                fixture.key,
                fixture.file_size_bytes,
                actual_size,
                path.display()
            );
        }
        let actual_sha = sha256_hex(&bytes);
        if actual_sha != fixture.sha256 {
            bail!(
                "fixture {} expected sha256 {} but found {} at {}",
                fixture.key,
                fixture.sha256,
                actual_sha,
                path.display()
            );
        }
        total_size_bytes = total_size_bytes.saturating_add(actual_size);
    }

    let bundle_digest = compute_media_fixture_bundle_digest(
        manifest.schema_version,
        &manifest.bundle_version,
        &manifest.fixtures,
    );
    if bundle_digest != manifest.bundle_digest {
        bail!(
            "media fixture bundle digest mismatch: manifest declared {}, computed {}",
            manifest.bundle_digest,
            bundle_digest
        );
    }
    if total_size_bytes > MEDIA_FIXTURE_BUNDLE_MAX_BYTES {
        bail!(
            "media fixture bundle is {} bytes, which exceeds the {} byte budget",
            total_size_bytes,
            MEDIA_FIXTURE_BUNDLE_MAX_BYTES
        );
    }

    println!(
        "verified media fixtures in {} ({} files, {} bytes)",
        fixture_root.display(),
        manifest.fixtures.len(),
        total_size_bytes
    );
    Ok(())
}

fn compute_media_fixture_bundle_digest(
    schema_version: u32,
    bundle_version: &str,
    fixtures: &[MediaFixtureManifestEntry],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("schema_version={schema_version}\n"));
    hasher.update(format!("bundle_version={bundle_version}\n"));

    let mut ordered = fixtures.to_vec();
    ordered.sort_by(|left, right| left.key.cmp(&right.key));
    for fixture in ordered {
        hasher.update(&fixture.key);
        hasher.update("\n");
        hasher.update(&fixture.relative_path);
        hasher.update("\n");
        hasher.update(&fixture.codec);
        hasher.update("\n");
        hasher.update(&fixture.profile);
        hasher.update("\n");
        hasher.update(fixture.bit_depth.to_string());
        hasher.update("\n");
        hasher.update(&fixture.container);
        hasher.update("\n");
        hasher.update(fixture.duration_ms.to_string());
        hasher.update("\n");
        hasher.update(fixture.width.to_string());
        hasher.update("x");
        hasher.update(fixture.height.to_string());
        hasher.update("\n");
        hasher.update(fixture.file_size_bytes.to_string());
        hasher.update("\n");
        hasher.update(&fixture.sha256);
        hasher.update("\n");
        hasher.update(fixture.audio_codec.as_deref().unwrap_or(""));
        hasher.update("\n");
    }
    hex_digest(hasher.finalize())
}

fn smoke_first_transcoded_movie(workspace_root: &Path) -> Result<()> {
    let web_app_dir = workspace_root.join("client").join("apps").join("web");
    let admin_app_dir = workspace_root
        .join("client")
        .join("apps")
        .join("server-web");
    npm(&web_app_dir).arg("install").status_ok("npm install")?;
    npm(&admin_app_dir)
        .arg("install")
        .status_ok("npm install (server-web)")?;
    build_web_bundle(workspace_root)?;
    npm(&web_app_dir)
        .arg("exec")
        .arg("playwright")
        .arg("install")
        .arg("chromium")
        .status_ok("npm exec playwright install chromium")?;
    npm(&web_app_dir)
        .arg("run")
        .arg("test:e2e")
        .arg("--")
        .arg("e2e/first-transcoded-movie.spec.ts")
        .status_ok("npm run test:e2e -- e2e/first-transcoded-movie.spec.ts")
}

fn install_meili(workspace_root: &Path) -> Result<()> {
    let pin = read_meili_pin(workspace_root)?;
    let asset_key = platform_asset_key()?;
    let asset = pin
        .assets
        .get(asset_key)
        .with_context(|| format!("missing pinned Meilisearch asset for {asset_key}"))?;

    let target_dir = workspace_root
        .join(".tools")
        .join("meilisearch")
        .join(&pin.version);
    fs::create_dir_all(&target_dir)?;
    let destination = target_dir.join(&asset.asset_name);

    if destination.is_file() {
        let existing = fs::read(&destination)
            .with_context(|| format!("failed to read {}", destination.display()))?;
        if sha256_hex(&existing) == asset.sha256 {
            ensure_executable(&destination)?;
            println!("meilisearch already installed at {}", destination.display());
            return Ok(());
        }
    }

    let url = format!(
        "https://github.com/meilisearch/meilisearch/releases/download/{}/{}",
        pin.version, asset.asset_name
    );
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(1800))
        .build()?;
    let response = client
        .get(&url)
        .send()
        .with_context(|| format!("failed to download {url}"))?;
    if !response.status().is_success() {
        bail!("failed to download {url}: {}", response.status());
    }
    let bytes = response.bytes()?.to_vec();
    let actual_sha = sha256_hex(&bytes);
    if actual_sha != asset.sha256 {
        bail!(
            "checksum mismatch for {}: expected {}, got {}",
            asset.asset_name,
            asset.sha256,
            actual_sha
        );
    }

    let temp_path = destination.with_extension("download");
    {
        let mut file = fs::File::create(&temp_path)
            .with_context(|| format!("failed to create {}", temp_path.display()))?;
        file.write_all(&bytes)
            .with_context(|| format!("failed to write {}", temp_path.display()))?;
        file.flush()
            .with_context(|| format!("failed to flush {}", temp_path.display()))?;
    }
    fs::rename(&temp_path, &destination).with_context(|| {
        format!(
            "failed to move downloaded meilisearch into place at {}",
            destination.display()
        )
    })?;
    ensure_executable(&destination)?;
    println!("installed meilisearch to {}", destination.display());
    Ok(())
}

fn read_meili_pin(workspace_root: &Path) -> Result<MeiliPin> {
    let path = workspace_root
        .join("tools")
        .join("meilisearch")
        .join("pin.json");
    let contents =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&contents).with_context(|| format!("failed to parse {}", path.display()))
}

fn platform_asset_key() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("linux-x86_64"),
        ("linux", "aarch64") => Ok("linux-aarch64"),
        ("macos", "x86_64") => Ok("macos-x86_64"),
        ("macos", "aarch64") => Ok("macos-aarch64"),
        ("windows", "x86_64") => Ok("windows-x86_64"),
        (os, arch) => bail!("unsupported platform for pinned Meilisearch: {os}/{arch}"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_digest(digest)
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    let bytes = bytes.as_ref();
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn ensure_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let metadata =
            fs::metadata(path).with_context(|| format!("failed to stat {}", path.display()))?;
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)
            .with_context(|| format!("failed to chmod {}", path.display()))?;
    }

    Ok(())
}

fn copy_directory_contents(source: &Path, destination: &Path) -> Result<()> {
    for entry in
        fs::read_dir(source).with_context(|| format!("failed to read {}", source.display()))?
    {
        let entry = entry?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            fs::create_dir_all(&destination_path)
                .with_context(|| format!("failed to create {}", destination_path.display()))?;
            copy_directory_contents(&source_path, &destination_path)?;
        } else if metadata.is_file() {
            fs::copy(&source_path, &destination_path).with_context(|| {
                format!(
                    "failed to copy {} to {}",
                    source_path.display(),
                    destination_path.display()
                )
            })?;
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct MeiliPin {
    version: String,
    assets: std::collections::BTreeMap<String, MeiliPinnedAsset>,
}

#[derive(Debug, Deserialize)]
struct MeiliPinnedAsset {
    asset_name: String,
    sha256: String,
}

fn cargo(workspace_root: &Path) -> Command {
    let mut command = Command::new("cargo");
    command.current_dir(workspace_root);
    command
}

fn npm(working_dir: &Path) -> Command {
    // On Windows npm ships as a batch shim, which `Command` will not resolve from a bare `npm`.
    let program = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let mut command = Command::new(program);
    command.current_dir(working_dir);
    command
}

trait CommandExt {
    fn status_ok(&mut self, description: &str) -> Result<()>;
}

impl CommandExt for Command {
    fn status_ok(&mut self, description: &str) -> Result<()> {
        let status = self
            .status()
            .with_context(|| format!("failed to start {description}"))?;
        ensure_success(status, description)
    }
}

fn ensure_success(status: ExitStatus, description: &str) -> Result<()> {
    if status.success() {
        Ok(())
    } else {
        bail!("{description} exited with status {status}")
    }
}
