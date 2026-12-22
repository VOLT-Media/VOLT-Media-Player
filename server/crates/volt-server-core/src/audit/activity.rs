//! Turns the audit log into something a server owner can read: what each entry is about, which
//! entries are only routine, and the names behind the ids.

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use serde_json::Value;

use crate::audit::model::{ActivityKind, AuditEntry};
use crate::persistence::sql::runtime::{SqlArg, SqlRuntime, StoreDatastore};

/// Changes to accounts. Other identity and security entries count as sign-ins.
const PEOPLE_ACTIONS: &[&str] = &[
    "accept_invite",
    "bootstrap_owner",
    "create_account",
    "create_invite_link",
    "create_password_reset_link",
    "create_user",
    "delete_account_link",
    "delete_user",
    "grant_global_entitlement",
    "grant_scoped_entitlement",
    "join_with_single_sign_on",
    "set_account_profile",
    "set_user_disabled",
    "set_user_display_name",
    "set_user_library_access",
    "set_user_name",
    "set_user_password",
    "set_user_policy",
    "set_user_role",
    "transfer_ownership",
];

/// Playback and personal lists. These are stored under the library and operations categories.
const WATCHING_ACTIONS: &[&str] = &[
    "add_playlist_items",
    "create_playlist",
    "delete_playlist",
    "end_playback_session",
    "move_playlist_item",
    "remove_playlist_items",
    "remove_playlist_share",
    "report_playback_progress",
    "seek_playback_session",
    "set_playback_bookmark_position",
    "set_user_item_favorite",
    "set_user_item_played",
    "set_user_item_rating",
    "start_playback",
    "stop_stream",
    "update_playlist",
    "upsert_playlist_share",
];

/// Changes to the server itself that are stored as security entries.
const SERVER_ACTIONS: &[&str] = &[
    "backup_created",
    "backup_deleted",
    "backup_downloaded",
    "backup_settings_changed",
    "backup_uploaded",
    "configure_remote_access",
    "restore_failed",
    "restore_requested",
    "rotate_jwt_signing_key",
    "rotate_server_credentials",
    "server_restored",
    "set_server_access_policy",
    "set_tmdb_api_key",
    "single_sign_on_removed",
    "single_sign_on_updated",
];

/// Things apps and the server do by themselves, many times a day.
const ROUTINE_ACTIONS: &[&str] = &[
    "derive_pending_seek_artifacts",
    "derive_pending_subtitle_artifacts",
    "derive_pending_trickplay_artifacts",
    "probe_pending_library_sources",
    "prune_event_log",
    "refresh_failed",
    "refresh_session",
    "report_playback_progress",
    "resolve_pending_library_metadata",
    "save_display_preferences",
    "seek_playback_session",
    "set_playback_bookmark_position",
    "update_device_capabilities",
];

/// Routine only when the server started it.
const SERVER_STARTED_ACTIONS: &[&str] = &["run_job_now", "scan_library_root"];

/// Keeps each query well under the parameter limits of SQLite and PostgreSQL.
const NAMES_PER_QUERY: usize = 400;

fn quoted(actions: &[&str]) -> String {
    actions
        .iter()
        .map(|action| format!("'{action}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn kind_clause(kind: ActivityKind) -> String {
    let people = quoted(PEOPLE_ACTIONS);
    let watching = quoted(WATCHING_ACTIONS);
    let server = quoted(SERVER_ACTIONS);
    match kind {
        ActivityKind::SignIns => format!(
            "(category IN ('identity', 'security', 'authorization')
                AND action NOT IN ({people}, {watching}, {server}))"
        ),
        ActivityKind::People => format!("action IN ({people})"),
        ActivityKind::Libraries => {
            format!(
                "(category = 'library'
                AND action NOT IN ({watching}, {server}))"
            )
        }
        ActivityKind::Watching => format!("action IN ({watching})"),
        ActivityKind::Server => {
            format!(
                "(action IN ({server}) OR (category = 'operations' AND action NOT IN ({watching})))"
            )
        }
    }
}

/// A new browser that is let in automatically leaves a request and an approval before the sign-in
/// that matters. A request that is waiting for an answer stays visible.
pub(super) fn not_routine_clause() -> String {
    format!(
        "NOT (action IN ({routine})
            OR (origin = 'system' AND action IN ({server_started}))
            OR (action = 'approve_client' AND summary_json LIKE '%\"automatic\":%')
            OR (action = 'request_client_authorization' AND EXISTS (
                SELECT 1 FROM audit_log approval
                 WHERE approval.resource_kind = audit_log.resource_kind
                   AND approval.resource_id = audit_log.resource_id
                   AND approval.action = 'approve_client'
                   AND approval.summary_json LIKE '%\"automatic\":%')))",
        routine = quoted(ROUTINE_ACTIONS),
        server_started = quoted(SERVER_STARTED_ACTIONS),
    )
}

/// Someone who can't get in has no account id on the entry, only the username they typed.
pub(super) fn push_involves_clause(
    user_id: &str,
    username: Option<&str>,
    clauses: &mut Vec<String>,
    args: &mut Vec<SqlArg>,
) -> Result<()> {
    let mut options = vec![
        "actor_user_id = {}",
        "(resource_kind = 'user' AND resource_id = {})",
        "(target_kind = 'user' AND target_id = {})",
    ];
    args.extend((0..3).map(|_| SqlArg::Text(user_id.to_string())));
    if let Some(username) = username {
        let typed = serde_json::to_string(username)?.to_lowercase();
        let typed = typed
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_");
        options.push("(action = 'sign_in_failed' AND LOWER(summary_json) LIKE {} ESCAPE '!')");
        args.push(SqlArg::Text(format!("%\"attempted!_username\":{typed}%")));
    }
    clauses.push(format!("({})", options.join(" OR ")));
    Ok(())
}

fn mentioned_ids(entries: &[AuditEntry]) -> Vec<String> {
    let mut ids = BTreeSet::new();
    for entry in entries {
        ids.extend(entry.actor.user_id.map(|id| id.to_string()));
        ids.extend(entry.actor.device_id.map(|id| id.to_string()));
        ids.extend(entry.resource.iter().map(|resource| resource.id.clone()));
        ids.extend(entry.target.iter().map(|target| target.id.clone()));
        ids.extend(
            entry
                .summary_json
                .get("item_id")
                .and_then(Value::as_str)
                .map(str::to_string),
        );
    }
    ids.into_iter()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .collect()
}

pub(super) async fn load_names(
    datastore: &StoreDatastore,
    entries: &[AuditEntry],
) -> Result<HashMap<String, String>> {
    let ids = mentioned_ids(entries);
    let mut names = HashMap::new();
    for ids in ids.chunks(NAMES_PER_QUERY) {
        for source in NAME_SOURCES {
            collect_names(datastore, source, ids, &mut names).await?;
        }
        let missing = ids
            .iter()
            .filter(|id| !names.contains_key(*id))
            .cloned()
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            collect_removed_names(datastore, &missing, &mut names).await?;
        }
    }
    Ok(names)
}

/// Each query returns `id` and `name`, and ends where its list of ids goes.
const NAME_SOURCES: &[&str] = &[
    "SELECT user_id AS id, display_name AS name FROM users WHERE user_id",
    "SELECT device_id AS id, COALESCE(custom_name, name) AS name FROM devices WHERE device_id",
    "SELECT library_root_id AS id, name FROM library_roots WHERE library_root_id",
    "SELECT movie_id AS id, title AS name FROM movies WHERE movie_id",
    "SELECT series_id AS id, title AS name FROM series WHERE series_id",
    "SELECT n.season_id AS id, s.title || ', ' || n.title AS name
       FROM seasons n JOIN series s ON s.series_id = n.series_id WHERE n.season_id",
    "SELECT e.episode_id AS id, s.title || ', ' || e.title AS name
       FROM episodes e JOIN series s ON s.series_id = e.series_id WHERE e.episode_id",
    "SELECT playlist_id AS id, name FROM playlists WHERE playlist_id",
    "SELECT collection_id AS id, name FROM collections WHERE collection_id",
    "SELECT p.playback_session_id AS id,
            COALESCE(m.title, s.title || ', ' || e.title) AS name
       FROM playback_sessions p
       LEFT JOIN movies m ON m.movie_id = p.item_id
       LEFT JOIN episodes e ON e.episode_id = p.item_id
       LEFT JOIN series s ON s.series_id = e.series_id
      WHERE p.playback_session_id",
];

fn id_list(ids: &[String]) -> (String, Vec<SqlArg>) {
    (
        vec!["{}"; ids.len()].join(", "),
        ids.iter().cloned().map(SqlArg::Text).collect(),
    )
}

async fn collect_names(
    datastore: &StoreDatastore,
    source: &str,
    ids: &[String],
    names: &mut HashMap<String, String>,
) -> Result<()> {
    let (list, args) = id_list(ids);
    let sql = format!("{source} IN ({list})");
    for row in SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await? {
        if let Some(name) = row.opt_text("name")? {
            names.insert(row.text("id")?, name);
        }
    }
    Ok(())
}

/// People and libraries that are gone keep the name they had when they were removed.
async fn collect_removed_names(
    datastore: &StoreDatastore,
    ids: &[String],
    names: &mut HashMap<String, String>,
) -> Result<()> {
    let (list, args) = id_list(ids);
    let sql = format!(
        "SELECT resource_id, summary_json FROM audit_log
          WHERE resource_kind IN ('user', 'library_root')
            AND action IN ('delete_user', 'remove_library_root')
            AND resource_id IN ({list})"
    );
    for row in SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await? {
        let summary: Value = serde_json::from_str(&row.text("summary_json")?)?;
        let name = ["display_name", "name"]
            .iter()
            .find_map(|key| summary.get(key).and_then(Value::as_str));
        if let Some(name) = name {
            names.insert(row.text("resource_id")?, name.to_string());
        }
    }
    Ok(())
}
