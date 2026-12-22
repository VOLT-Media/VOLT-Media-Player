use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use serde_json::json;
use uuid::Uuid;
use volt_model::jobs::{JobRunState, JobSchedule};

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::backups::BackupUpload;
use crate::backups::jobs::SERVER_BACKUP_JOB_ID;
use crate::backups::model::{
    BackupEntry, BackupFrequency, BackupOverview, BackupSettings, BackupTrigger, RestoreResult,
};
use crate::jobs::model::{JobRunFilter, JobsPage};

impl App {
    pub fn backup_overview(&self, actor: &ActorContext) -> Result<BackupOverview> {
        self.ensure_backup_access(actor)?;
        let settings = self.backups.settings()?;
        if let Some(reason) = self.backups.unsupported_reason() {
            return Ok(BackupOverview {
                unsupported_reason: Some(reason),
                directory: String::new(),
                settings,
                backups: Vec::new(),
                running: false,
                next_run_at_ms: None,
                last_error: None,
                restore_pending: false,
                last_restore: None,
            });
        }
        let last_run = self
            .jobs
            .list_runs(
                JobRunFilter {
                    job_id: Some(SERVER_BACKUP_JOB_ID.to_string()),
                    ..JobRunFilter::default()
                },
                JobsPage::new(1, 0)?,
            )?
            .nodes
            .into_iter()
            .next();
        let queued_or_running = last_run
            .as_ref()
            .is_some_and(|run| matches!(run.state, JobRunState::Queued | JobRunState::Running));
        // A restored database remembers the backup it came from as still running.
        let last_error = last_run
            .filter(|run| {
                run.state == JobRunState::Failed
                    && run.error_code.as_deref() != Some("host_restarted")
            })
            .and_then(|run| run.error_message);
        let (backups, folder_error) = match self.backups.list() {
            Ok(backups) => (backups, None),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        Ok(BackupOverview {
            unsupported_reason: None,
            directory: self.backups.directory()?.to_string_lossy().into_owned(),
            settings,
            backups,
            running: queued_or_running || self.backups.is_running(),
            next_run_at_ms: self
                .jobs
                .get_job(SERVER_BACKUP_JOB_ID)?
                .and_then(|job| job.next_run_at_ms),
            last_error: folder_error.or(last_error),
            restore_pending: self.backups.restore_pending(),
            last_restore: self.backups.last_restore(),
        })
    }

    /// Queues a backup and returns at once. The overview shows when it is done.
    pub fn start_backup_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
    ) -> Result<()> {
        self.ensure_backup_access(actor)?;
        self.ensure_backups_supported()?;
        self.jobs
            .run_job_now(action, actor, SERVER_BACKUP_JOB_ID)
            .map(|_| ())
    }

    /// Makes a backup before returning, for the command line and Jellyfin clients.
    pub fn create_backup_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        include_artwork: Option<bool>,
    ) -> Result<BackupEntry> {
        self.ensure_backup_access(actor)?;
        let backup = self
            .backups
            .create(BackupTrigger::Manual, include_artwork)?;
        self.record_backup_action(action, actor, "backup_created", &backup.file_name)?;
        Ok(backup)
    }

    pub fn backups(&self, actor: &ActorContext) -> Result<Vec<BackupEntry>> {
        self.ensure_backup_access(actor)?;
        self.ensure_backups_supported()?;
        self.backups.list()
    }

    pub fn backup(&self, actor: &ActorContext, file_name: &str) -> Result<Option<BackupEntry>> {
        self.ensure_backup_access(actor)?;
        self.backups.find(file_name)
    }

    pub fn delete_backup_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        file_name: &str,
    ) -> Result<()> {
        self.ensure_backup_access(actor)?;
        let backup = self.backups.delete(file_name)?;
        self.record_backup_action(action, actor, "backup_deleted", &backup.file_name)
    }

    pub fn save_backup_settings_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        settings: BackupSettings,
    ) -> Result<BackupSettings> {
        self.ensure_backup_access(actor)?;
        self.ensure_backups_supported()?;
        let current = self.backups.settings()?;
        if settings.directory != current.directory {
            // Backups hold every account's secrets, so only the owner may send them elsewhere.
            self.ensure_owner(actor)?;
        }
        let saved = self.backups.save_settings(settings)?;
        self.jobs
            .set_job_schedule(action, actor, SERVER_BACKUP_JOB_ID, saved.schedule())?;
        self.jobs.enable_job(action, actor, SERVER_BACKUP_JOB_ID)?;
        self.record_backup_action(action, actor, "backup_settings_changed", "settings")?;
        Ok(saved)
    }

    /// Keeps the backup settings right when the schedule is changed from the task list.
    pub(super) fn sync_backup_schedule(&self, schedule: &JobSchedule) -> Result<()> {
        let mut settings = self.backups.settings()?;
        match schedule {
            JobSchedule::Manual => settings.frequency = BackupFrequency::Off,
            JobSchedule::Daily {
                hour,
                minute,
                timezone,
            } => {
                settings.frequency = BackupFrequency::Daily;
                (settings.hour, settings.minute) = (*hour, *minute);
                settings.timezone = timezone.clone();
            }
            JobSchedule::Weekly {
                weekday,
                hour,
                minute,
                timezone,
            } => {
                settings.frequency = BackupFrequency::Weekly;
                settings.weekday = *weekday;
                (settings.hour, settings.minute) = (*hour, *minute);
                settings.timezone = timezone.clone();
            }
            JobSchedule::OnceAt { .. } | JobSchedule::Interval { .. } => {
                bail!("Server backups can run daily or weekly.")
            }
        }
        self.backups.save_settings(settings).map(|_| ())
    }

    /// Returns a short-lived ticket for downloading one backup. The owner's password is
    /// asked for because the file holds everything needed to take over the server.
    pub fn begin_backup_download_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        file_name: &str,
        password: &str,
    ) -> Result<String> {
        self.confirm_owner(actor, Some(password))?;
        let ticket = self.backups.begin_download(file_name, actor.session_id())?;
        self.record_backup_action(action, actor, "backup_downloaded", file_name)?;
        Ok(ticket)
    }

    /// The file behind a download ticket, while the session that asked is still signed in.
    pub fn backup_download_path(&self, ticket: &str, request_is_remote: bool) -> Result<PathBuf> {
        let (path, session) = self
            .backups
            .download(ticket)
            .ok_or_else(|| anyhow!("This download link has expired."))?;
        if let Some(session) = session {
            let actor = self
                .identity
                .actor_for_active_session(session, request_is_remote)?;
            self.ensure_owner(&actor)?;
        }
        Ok(path)
    }

    pub fn begin_backup_upload(&self, actor: &ActorContext) -> Result<BackupUpload> {
        self.ensure_owner(actor)?;
        self.backups.begin_upload()
    }

    pub fn finish_backup_upload_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        upload: BackupUpload,
    ) -> Result<BackupEntry> {
        self.ensure_owner(actor)?;
        let backup = upload.finish()?;
        self.record_backup_action(action, actor, "backup_uploaded", &backup.file_name)?;
        Ok(backup)
    }

    /// Checks a backup and prepares it to replace this server's data at the next start.
    /// First saves the current data as a backup of its own, so the step can be undone.
    /// The caller asks for the restart.
    pub fn restore_backup_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        file_name: &str,
        password: Option<&str>,
        keep_client: Option<Uuid>,
    ) -> Result<()> {
        self.confirm_owner(actor, password)?;
        let backup = self
            .backups
            .find(file_name)?
            .ok_or_else(|| anyhow!("That backup no longer exists."))?;
        self.stage_restore(action, actor, &backup, keep_client)
    }

    /// Prepares a restore from a backup file anywhere on this computer.
    pub fn restore_backup_file_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        path: &Path,
    ) -> Result<()> {
        self.ensure_owner(actor)?;
        let metadata = std::fs::metadata(path)
            .map_err(|error| anyhow!("Could not open {}: {error}", path.display()))?;
        let backup = BackupEntry {
            file_name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.to_path_buf(),
            size_bytes: metadata.len(),
            modified_at_ms: 0,
            uploaded: false,
            manifest: None,
        };
        self.stage_restore(action, actor, &backup, None)
    }

    fn stage_restore(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        backup: &BackupEntry,
        keep_client: Option<Uuid>,
    ) -> Result<()> {
        self.record_backup_action(action, actor, "restore_requested", &backup.file_name)?;
        self.backups.stage_restore(backup, keep_client)?;
        // Taken last, so that it holds everything up to this moment.
        if let Err(error) = self.backups.create(BackupTrigger::BeforeRestore, None) {
            self.backups.cancel_restore()?;
            return Err(error
                .context("The current data could not be saved first, so nothing was restored."));
        }
        Ok(())
    }

    /// Notes a finished restore in the activity log of the server that came out of it.
    pub fn record_restore_result(&self, result: &RestoreResult) -> Result<()> {
        self.record_backup_action(
            &self.system_action_context(),
            &self.system_actor(),
            if result.succeeded {
                "server_restored"
            } else {
                "restore_failed"
            },
            &result.backup_file_name,
        )
    }

    fn confirm_owner(&self, actor: &ActorContext, password: Option<&str>) -> Result<()> {
        if actor.is_system {
            return Ok(());
        }
        let Some(password) = password else {
            bail!("Enter the owner's password to continue.");
        };
        self.identity
            .confirm_owner_password(actor, password)
            .map_err(|error| match error.to_string().as_str() {
                "Invalid current password." => anyhow!("That password is not right."),
                _ => error,
            })
    }

    fn ensure_backup_access(&self, actor: &ActorContext) -> Result<()> {
        if actor.is_system {
            return Ok(());
        }
        self.authz
            .can_manage_backups(actor)
            .map_err(|error| anyhow!(error.to_string()))
    }

    fn ensure_backups_supported(&self) -> Result<()> {
        match self.backups.unsupported_reason() {
            Some(reason) => bail!(reason),
            None => Ok(()),
        }
    }

    fn record_backup_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        name: &str,
        file_name: &str,
    ) -> Result<()> {
        let summary = json!({ "file_name": file_name });
        let event = self.audit.record_event(
            action,
            &format!("operations.{name}"),
            &summary,
            AuditInsertRow {
                category: AuditCategory::Security,
                action: name.to_string(),
                outcome: if name == "restore_failed" {
                    AuditOutcome::Failed
                } else {
                    AuditOutcome::Succeeded
                },
                origin: action.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "backup".to_string(),
                    id: file_name.to_string(),
                }),
                target: None,
                summary_json: summary.clone(),
            },
        )?;
        self.event_bus.publish_committed(event)
    }
}
