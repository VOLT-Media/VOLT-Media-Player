use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use volt_model::jobs::{JobSchedule, JobWeekday};

pub const BACKUP_FORMAT: &str = "volt-backup";
pub const BACKUP_FORMAT_VERSION: u32 = 1;
pub const MAX_KEPT_BACKUPS: u32 = 365;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupTrigger {
    Manual,
    Scheduled,
    /// Taken automatically just before a restore replaces the server's data.
    BeforeRestore,
}

impl BackupTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Scheduled => "scheduled",
            Self::BeforeRestore => "before-restore",
        }
    }
}

/// First entry of every archive: what is inside and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub format: String,
    pub format_version: u32,
    pub server_id: String,
    pub server_name: String,
    pub server_version: String,
    pub schema_version: i64,
    pub created_at_ms: u64,
    pub trigger: BackupTrigger,
    pub data_dir: String,
    pub includes_artwork: bool,
    pub database_bytes: u64,
    pub database_sha256: String,
    pub users: u64,
    pub libraries: u64,
    pub titles: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupEntry {
    pub file_name: String,
    pub path: std::path::PathBuf,
    pub size_bytes: u64,
    pub modified_at_ms: u64,
    pub uploaded: bool,
    /// Missing when the file is damaged or is not a VOLT backup.
    pub manifest: Option<BackupManifest>,
}

impl BackupEntry {
    pub fn created_at_ms(&self) -> u64 {
        self.manifest
            .as_ref()
            .map_or(self.modified_at_ms, |manifest| manifest.created_at_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupFrequency {
    Off,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    pub frequency: BackupFrequency,
    pub weekday: JobWeekday,
    pub hour: u8,
    pub minute: u8,
    pub timezone: String,
    /// How many scheduled backups to keep. Others stay until someone deletes them.
    pub keep: u32,
    pub include_artwork: bool,
    /// Where backups are written. `None` is the `backups` folder next to the database.
    pub directory: Option<String>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            frequency: BackupFrequency::Daily,
            weekday: JobWeekday::Sunday,
            hour: 3,
            minute: 0,
            timezone: "UTC".to_string(),
            keep: 7,
            include_artwork: true,
            directory: None,
        }
    }
}

impl BackupSettings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.hour < 24 && self.minute < 60,
            "Choose a valid time of day for backups."
        );
        ensure!(
            self.timezone.parse::<chrono_tz::Tz>().is_ok(),
            "The time zone \"{}\" is not recognised.",
            self.timezone
        );
        ensure!(
            (1..=MAX_KEPT_BACKUPS).contains(&self.keep),
            "Keep between 1 and {MAX_KEPT_BACKUPS} scheduled backups."
        );
        Ok(())
    }

    pub fn schedule(&self) -> JobSchedule {
        match self.frequency {
            BackupFrequency::Off => JobSchedule::Manual,
            BackupFrequency::Daily => JobSchedule::Daily {
                hour: self.hour,
                minute: self.minute,
                timezone: self.timezone.clone(),
            },
            BackupFrequency::Weekly => JobSchedule::Weekly {
                weekday: self.weekday,
                hour: self.hour,
                minute: self.minute,
                timezone: self.timezone.clone(),
            },
        }
    }
}

/// How the last restore ended, kept beside the database so it survives the swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub succeeded: bool,
    pub backup_file_name: String,
    pub backup_created_at_ms: u64,
    pub finished_at_ms: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupOverview {
    /// Why this server cannot make backups itself, for example when it uses PostgreSQL.
    pub unsupported_reason: Option<String>,
    pub directory: String,
    pub settings: BackupSettings,
    pub backups: Vec<BackupEntry>,
    pub running: bool,
    pub next_run_at_ms: Option<u64>,
    pub last_error: Option<String>,
    pub restore_pending: bool,
    pub last_restore: Option<RestoreResult>,
}
