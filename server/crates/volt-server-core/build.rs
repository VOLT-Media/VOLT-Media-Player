use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "src/persistence/migrations/assets.rs"]
mod migration_assets;

const SECRET_ENV: &str = "VOLT_SMG_REGISTRATION_SECRET";
const TMDB_KEY_ENV: &str = "VOLT_TMDB_API_KEY";
const OBFUSCATION_KEY: &[u8] = b"volt-smg-obfuscation-v1";

fn main() {
    println!("cargo:rerun-if-env-changed={SECRET_ENV}");
    println!("cargo:rerun-if-env-changed={TMDB_KEY_ENV}");
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR should be set"));
    compile_migration_bundle(&out_dir);

    let output_path = out_dir.join("smg_embedded_secret.rs");

    fs::write(
        output_path,
        embedded_value("EMBEDDED_SMG_REGISTRATION_SECRET", SECRET_ENV),
    )
    .expect("should write embedded SMG secret module");
    fs::write(
        out_dir.join("tmdb_embedded_key.rs"),
        embedded_value("EMBEDDED_TMDB_API_KEY", TMDB_KEY_ENV),
    )
    .expect("should write embedded TMDB key module");
}

/// Rust source for a constant that holds the obfuscated value of a build variable.
fn embedded_value(constant: &str, variable: &str) -> String {
    let value = env::var(variable)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    match value {
        Some(value) => {
            let obfuscated = value
                .as_bytes()
                .iter()
                .enumerate()
                .map(|(index, byte)| {
                    byte ^ OBFUSCATION_KEY[index % OBFUSCATION_KEY.len()]
                        ^ (index as u8).wrapping_mul(31)
                })
                .collect::<Vec<_>>();
            format!("pub const {constant}: Option<&[u8]> = Some(&{obfuscated:?});\n")
        }
        None => format!("pub const {constant}: Option<&[u8]> = None;\n"),
    }
}

fn compile_migration_bundle(out_dir: &Path) {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let db_root = manifest_dir.join("src/persistence/db");
    watch_tree(&db_root);

    let bundle = migration_assets::compile_source_bundle(&db_root)
        .unwrap_or_else(|error| panic!("failed to compile migration bundle: {error}"));
    let catalog_bytes = migration_assets::encode_catalog(&bundle.catalog)
        .unwrap_or_else(|error| panic!("failed to encode migration catalog: {error}"));
    let compressed_catalog =
        zstd::stream::encode_all(catalog_bytes.as_slice(), zstd::zstd_safe::max_c_level())
            .unwrap_or_else(|error| panic!("failed to compress migration catalog: {error}"));
    let compressed_payload = zstd::stream::encode_all(
        bundle.payload_bytes.as_slice(),
        zstd::zstd_safe::max_c_level(),
    )
    .unwrap_or_else(|error| panic!("failed to compress migration payload: {error}"));

    fs::write(
        out_dir.join("migration_catalog.json.zst"),
        compressed_catalog,
    )
    .expect("should write migration catalog");
    fs::write(
        out_dir.join("migration_payload.bin.zst"),
        compressed_payload,
    )
    .expect("should write migration payload");
}

fn watch_tree(root: &Path) {
    if !root.exists() {
        return;
    }

    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        println!("cargo:rerun-if-changed={}", dir.display());
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}
