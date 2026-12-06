use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};

use crate::persistence::migrations::MigrationMode;
use crate::persistence::postgres::PostgresServices;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::persistence::sqlite::services::SqliteServices;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatastoreEngine {
    Sqlite,
    Postgres,
}

impl DatastoreEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DatastoreConfigSource {
    ConfigUrl,
    EnvDbUrl,
    EnvDbPath,
    DefaultSqlite,
}

impl DatastoreConfigSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ConfigUrl => "app_config_url",
            Self::EnvDbUrl => "VOLT_DB_URL",
            Self::EnvDbPath => "VOLT_DB_PATH",
            Self::DefaultSqlite => "default_sqlite",
        }
    }
}

#[derive(Clone, Debug)]
pub struct DatastoreConfig {
    pub engine: DatastoreEngine,
    pub database_url: String,
    pub redacted_database_url: String,
    pub source: DatastoreConfigSource,
    pub data_dir: PathBuf,
    pub migration_mode: MigrationMode,
}

#[derive(Clone)]
pub enum DatastoreServices {
    Sqlite(SqliteServices),
    Postgres(PostgresServices),
}

impl DatastoreServices {
    pub async fn new(config: &DatastoreConfig) -> Result<Self> {
        Ok(match config.engine {
            DatastoreEngine::Sqlite => Self::Sqlite(
                SqliteServices::new_with_mode(&config.database_url, config.migration_mode).await?,
            ),
            DatastoreEngine::Postgres => Self::Postgres(
                PostgresServices::new_with_mode(&config.database_url, config.migration_mode)
                    .await?,
            ),
        })
    }

    pub fn engine(&self) -> DatastoreEngine {
        match self {
            Self::Sqlite(_) => DatastoreEngine::Sqlite,
            Self::Postgres(_) => DatastoreEngine::Postgres,
        }
    }

    pub fn datastore(&self) -> StoreDatastore {
        match self {
            Self::Sqlite(services) => services.datastore(),
            Self::Postgres(services) => services.datastore(),
        }
    }
}

impl DatastoreConfig {
    pub fn sqlite(
        database_url: impl Into<String>,
        source: DatastoreConfigSource,
        data_dir: impl Into<PathBuf>,
        migration_mode: MigrationMode,
    ) -> Self {
        let database_url = database_url.into();
        Self {
            engine: DatastoreEngine::Sqlite,
            redacted_database_url: database_url.clone(),
            database_url,
            source,
            data_dir: data_dir.into(),
            migration_mode,
        }
    }

    pub fn postgres(
        database_url: impl Into<String>,
        redacted_database_url: impl Into<String>,
        source: DatastoreConfigSource,
        data_dir: impl Into<PathBuf>,
        migration_mode: MigrationMode,
    ) -> Self {
        Self {
            engine: DatastoreEngine::Postgres,
            database_url: database_url.into(),
            redacted_database_url: redacted_database_url.into(),
            source,
            data_dir: data_dir.into(),
            migration_mode,
        }
    }

    pub fn safe_database_url(&self) -> &str {
        if self.redacted_database_url.is_empty() {
            &self.database_url
        } else {
            &self.redacted_database_url
        }
    }
}

pub fn resolve_datastore_config_from_env(
    data_dir: impl Into<PathBuf>,
    migration_mode: MigrationMode,
) -> Result<DatastoreConfig> {
    let data_dir = data_dir.into();
    let default_sqlite_path = data_dir.join("volt.sqlite3");
    resolve_datastore_config_from_env_with_default(default_sqlite_path, data_dir, migration_mode)
}

pub fn resolve_datastore_config_from_env_with_default(
    default_sqlite_path: impl Into<PathBuf>,
    data_dir: impl Into<PathBuf>,
    migration_mode: MigrationMode,
) -> Result<DatastoreConfig> {
    resolve_datastore_config_with_default(None, default_sqlite_path, data_dir, migration_mode)
}

pub fn resolve_datastore_config_with_default(
    explicit_database_url: Option<String>,
    default_sqlite_path: impl Into<PathBuf>,
    data_dir: impl Into<PathBuf>,
    migration_mode: MigrationMode,
) -> Result<DatastoreConfig> {
    let data_dir = data_dir.into();
    if let Some(raw_url) = explicit_database_url {
        let raw_url = raw_url.trim().to_string();
        if raw_url.is_empty() {
            bail!("AppConfig datastore URL cannot be empty");
        }
        return datastore_config_from_url(
            raw_url,
            DatastoreConfigSource::ConfigUrl,
            data_dir,
            migration_mode,
        );
    }

    if let Some(raw_url) = env_string("VOLT_DB_URL") {
        return datastore_config_from_url(
            raw_url,
            DatastoreConfigSource::EnvDbUrl,
            data_dir,
            migration_mode,
        );
    }

    if let Some(db_path) = env_string("VOLT_DB_PATH") {
        return Ok(DatastoreConfig::sqlite(
            db_path,
            DatastoreConfigSource::EnvDbPath,
            data_dir,
            migration_mode,
        ));
    }

    Ok(DatastoreConfig::sqlite(
        format!("sqlite://{}", default_sqlite_path.into().display()),
        DatastoreConfigSource::DefaultSqlite,
        data_dir,
        migration_mode,
    ))
}

pub fn datastore_config_from_url(
    raw_url: String,
    source: DatastoreConfigSource,
    data_dir: PathBuf,
    migration_mode: MigrationMode,
) -> Result<DatastoreConfig> {
    let parsed = url::Url::parse(&raw_url)
        .map_err(|error| anyhow!("invalid datastore URL from {}: {error}", source.as_str()))?;
    match parsed.scheme() {
        "sqlite" => Ok(DatastoreConfig::sqlite(
            raw_url,
            source,
            data_dir,
            migration_mode,
        )),
        "postgres" | "postgresql" => {
            let (database_url, redacted_url) = resolve_postgres_url(parsed)?;
            Ok(DatastoreConfig::postgres(
                database_url,
                redacted_url,
                source,
                data_dir,
                migration_mode,
            ))
        }
        scheme => bail!(
            "unsupported datastore URL scheme '{scheme}'; expected sqlite, postgres, or postgresql"
        ),
    }
}

fn resolve_postgres_url(mut url: url::Url) -> Result<(String, String)> {
    if url.host_str().is_none_or(|host| host.trim().is_empty()) {
        bail!("PostgreSQL datastore URL must include a host");
    }

    let database_name = url.path().trim_start_matches('/').trim();
    if database_name.is_empty() {
        bail!("PostgreSQL datastore URL must include a database name");
    }

    let sslmode = url
        .query_pairs()
        .find(|(key, _)| key == "sslmode")
        .map(|(_, value)| value.to_string());
    let Some(sslmode) = sslmode else {
        bail!("PostgreSQL datastore URL must include an explicit sslmode");
    };
    if !matches!(
        sslmode.as_str(),
        "disable" | "prefer" | "require" | "verify-ca" | "verify-full"
    ) {
        bail!(
            "unsupported PostgreSQL sslmode '{sslmode}'; expected disable, prefer, require, verify-ca, or verify-full"
        );
    }

    let username = env_string("VOLT_DB_USER")
        .or_else(|| {
            let username = url.username().trim();
            if username.is_empty() {
                None
            } else {
                Some(username.to_string())
            }
        })
        .ok_or_else(|| anyhow!("PostgreSQL datastore requires VOLT_DB_USER or a URL username"))?;
    let password = postgres_password(&url)?;

    url.set_username(&username)
        .map_err(|_| anyhow!("failed to set PostgreSQL username on datastore URL"))?;
    url.set_password(Some(&password))
        .map_err(|_| anyhow!("failed to set PostgreSQL password on datastore URL"))?;

    let mut redacted = url.clone();
    let _ = redacted.set_username("<redacted>");
    let _ = redacted.set_password(Some("<redacted>"));

    Ok((url.to_string(), redacted.to_string()))
}

fn postgres_password(url: &url::Url) -> Result<String> {
    if let Some(password_file) = env_string("VOLT_DB_PASSWORD_FILE") {
        let password = std::fs::read_to_string(&password_file).map_err(|error| {
            anyhow!(
                "failed to read VOLT_DB_PASSWORD_FILE {}: {error}",
                password_file
            )
        })?;
        let password = password.trim_end().to_string();
        if password.is_empty() {
            bail!("VOLT_DB_PASSWORD_FILE did not contain a password");
        }
        return Ok(password);
    }

    if let Some(password) = env_string_raw("VOLT_DB_PASSWORD") {
        return Ok(password);
    }

    url.password()
        .map(str::to_string)
        .filter(|password| !password.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "PostgreSQL datastore requires VOLT_DB_PASSWORD, VOLT_DB_PASSWORD_FILE, or a URL password"
            )
        })
}

fn env_string(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_string_raw(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_datastore_url_takes_precedence_over_default_sqlite_path() -> Result<()> {
        let config = resolve_datastore_config_with_default(
            Some("sqlite:///tmp/explicit-volt.sqlite3".to_string()),
            "/tmp/default-volt.sqlite3",
            "/tmp/volt-data",
            MigrationMode::Apply,
        )?;

        assert_eq!(config.source, DatastoreConfigSource::ConfigUrl);
        assert_eq!(config.database_url, "sqlite:///tmp/explicit-volt.sqlite3");

        Ok(())
    }

    #[test]
    fn postgres_url_requires_explicit_sslmode() {
        let error = datastore_config_from_url(
            "postgres://volt:secret@example.test/volt".to_string(),
            DatastoreConfigSource::EnvDbUrl,
            PathBuf::from("/tmp/volt"),
            MigrationMode::Apply,
        )
        .expect_err("missing sslmode should fail");

        assert!(
            error
                .to_string()
                .contains("must include an explicit sslmode")
        );
    }

    #[test]
    fn postgres_url_uses_redacted_safe_url() {
        let config = datastore_config_from_url(
            "postgres://volt:secret@example.test/volt?sslmode=disable".to_string(),
            DatastoreConfigSource::EnvDbUrl,
            PathBuf::from("/tmp/volt"),
            MigrationMode::Apply,
        )
        .expect("postgres config");

        assert_eq!(config.engine, DatastoreEngine::Postgres);
        assert!(config.database_url.contains("secret"));
        assert!(!config.safe_database_url().contains("secret"));
        assert!(config.safe_database_url().contains("redacted"));
    }

    #[tokio::test]
    async fn datastore_assembly_loads_info_through_store() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let config = DatastoreConfig::sqlite(
            format!("sqlite://{}", temp.path().join("volt.sqlite3").display()),
            DatastoreConfigSource::DefaultSqlite,
            temp.path(),
            MigrationMode::Apply,
        );

        let assembly = crate::persistence::assembly::DatastoreAssembly::connect(config).await?;
        let info = assembly.datastore_info_store().load().await?;
        let migrations = crate::persistence::migrations::list_embedded_migrations()?;
        let expected_migration_key = migrations.last().map(|migration| migration.key.as_str());

        assert_eq!(info.engine, DatastoreEngine::Sqlite);
        assert_eq!(
            info.current_migration_key.as_deref(),
            expected_migration_key
        );

        Ok(())
    }
}
