import { taskWording } from "./routes/tasks-page";

export type ActivityEntry = {
  action: string;
  outcome: "SUCCEEDED" | "DENIED" | "FAILED";
  origin: string;
  actor: { userId: string | null; isSystem: boolean };
  actorName: string | null;
  deviceName: string | null;
  resource: { kind: string; id: string } | null;
  resourceName: string | null;
  target: { kind: string; id: string } | null;
  targetName: string | null;
  summaryJson: Record<string, unknown> | null;
};

/** Past tense, plain verb, and what it was done to: "renamed", "rename", "the library Films". */
type Phrase = [past: string, verb: string, object?: (entry: ActivityEntry) => string];

const text = (entry: ActivityEntry, key: string): string | null => {
  const value = entry.summaryJson?.[key];
  return typeof value === "string" && value.trim() ? value : null;
};
const isOn = (entry: ActivityEntry, key: string) => entry.summaryJson?.[key] === true;
const own = (entry: ActivityEntry) => entry.resource?.kind === "user" && entry.resource.id === entry.actor.userId;

const person = (entry: ActivityEntry) => own(entry) ? "their own account"
  : (entry.resource?.kind === "user" ? entry.resourceName : entry.targetName) ?? text(entry, "display_name") ?? text(entry, "username") ?? "someone";
const theirs = (thing: string) => (entry: ActivityEntry) => own(entry) ? `their ${thing}` : `${person(entry)}’s ${thing}`;
const library = (entry: ActivityEntry) => {
  const name = text(entry, "name") ?? entry.resourceName;
  return name ? `the library ${name}` : "a library";
};
const title = (entry: ActivityEntry) => entry.resourceName ?? text(entry, "title") ?? "a title that is no longer here";
const titles = (thing: string) => (entry: ActivityEntry) => `the ${thing} for ${title(entry)}`;
const device = (entry: ActivityEntry) => text(entry, "name") ?? text(entry, "custom_name") ?? entry.resourceName ?? "a device";
const named = (thing: string) => (entry: ActivityEntry) => {
  const name = entry.resourceName ?? text(entry, "name");
  return name ? `the ${thing} ${name}` : `a ${thing}`;
};
const task = (entry: ActivityEntry) => {
  const id = text(entry, "job_id") ?? entry.resource?.id;
  if (!id) return "a task";
  if (id.startsWith("library.scan_root.")) return "a library scan";
  const { name } = taskWording({ id, displayName: "", description: null });
  return name ? `the task “${name}”` : "a task";
};
const plain = (thing: string) => () => thing;

const roleNames: Record<string, string> = { admin: "an admin", user: "a user", owner: "the owner" };

const phrases: Record<string, Phrase> = {
  // People
  bootstrap_owner: ["created the owner account for", "create the owner account for", person],
  create_user: ["added", "add", entry => `${person(entry)} as a new person`],
  set_user_display_name: ["changed", "change", theirs("display name")],
  set_user_name: ["changed", "change", theirs("username")],
  set_user_policy: ["changed", "change", entry => `what ${own(entry) ? "they" : person(entry)} can do`],
  set_user_library_access: ["changed", "change", entry => `which libraries ${own(entry) ? "they" : person(entry)} can see`],
  set_user_password: ["set", "set", entry => `a new password for ${person(entry)}`],
  set_account_profile: ["changed", "change", theirs("profile settings")],
  delete_user: ["removed", "remove", person],
  grant_global_entitlement: ["gave", "give", entry => `${person(entry)} a new permission`],
  grant_scoped_entitlement: ["gave", "give", entry => `${person(entry)} a new permission`],
  transfer_ownership: ["handed", "hand", plain("this server over to a new owner")],
  create_invite_link: ["made", "make", plain("an invite link")],
  create_password_reset_link: ["made", "make", plain("a password reset link")],
  delete_account_link: ["cancelled", "cancel", plain("an invite or reset link")],

  // Sign-ins and devices
  sign_out: ["signed out", "sign out"],
  refresh_session: ["stayed signed in", "stay signed in"],
  change_my_password: ["changed", "change", plain("their password")],
  reset_password_with_link: ["reset", "reset", theirs("password")],
  recover_authenticator: ["turned off", "turn off", theirs("two-step sign-in")],
  revoke_user_sessions: ["signed", "sign", entry => `${own(entry) ? "themselves" : person(entry)} out on ${text(entry, "except_session_id") ? "their other devices" : "every device"}`],
  approve_client: ["allowed", "allow", entry => `${device(entry)} to connect`],
  deny_client: ["refused", "refuse", entry => `to let ${device(entry)} connect`],
  revoke_client: ["blocked", "block", device],
  rename_current_device: ["renamed", "rename", entry => `their device to ${text(entry, "name") ?? "something else"}`],
  delete_device: ["removed", "remove", entry => entry.resourceName ?? "a device"],
  update_device_capabilities: ["updated", "update", plain("what their device can play")],

  // Libraries and titles
  add_library_root: ["added", "add", library],
  configure_library_root: ["set up", "set up", library],
  remove_library_root: ["removed", "remove", library],
  remove_library_root_path: ["removed", "remove", entry => `a folder from ${library(entry)}`],
  update_library_root_path: ["changed", "change", entry => `the folder of ${library(entry)}`],
  update_library_root_collection_type: ["changed", "change", entry => `the type of ${library(entry)}`],
  scan_library_root: ["scanned", "scan", library],
  probe_pending_library_sources: ["checked", "check", plain("new files")],
  resolve_pending_library_metadata: ["matched", "match", plain("new titles")],
  derive_pending_subtitle_artifacts: ["prepared", "prepare", plain("subtitles")],
  derive_pending_seek_artifacts: ["prepared", "prepare", plain("fast seeking")],
  derive_pending_trickplay_artifacts: ["made", "make", plain("preview pictures")],
  update_movie_metadata: ["edited", "edit", titles("details")],
  update_series_metadata: ["edited", "edit", titles("details")],
  update_season_metadata: ["edited", "edit", titles("details")],
  update_episode_metadata: ["edited", "edit", titles("details")],
  set_movie_primary_artwork: ["changed", "change", titles("poster")],
  set_series_primary_artwork: ["changed", "change", titles("poster")],
  delete_movie_primary_artwork: ["removed", "remove", titles("poster")],
  delete_series_primary_artwork: ["removed", "remove", titles("poster")],
  match_title: ["changed", "change", titles("match")],
  reset_title_match: ["reset", "reset", titles("match")],
  upload_subtitle: ["added", "add", entry => `subtitles to ${title(entry)}`],
  delete_subtitle_artifact: ["removed", "remove", entry => `subtitles from ${title(entry)}`],
  create_collection: ["made", "make", named("collection")],
  rename_collection: ["renamed", "rename", named("collection")],
  delete_collection: ["deleted", "delete", named("collection")],
  add_collection_items: ["added", "add", entry => `titles to ${named("collection")(entry)}`],
  remove_collection_items: ["removed", "remove", entry => `titles from ${named("collection")(entry)}`],

  approve_title_request: ["approved", "approve", entry => `the request for ${title(entry)}`],
  decline_title_request: ["declined", "decline", entry => `the request for ${title(entry)}`],
  send_title_request: ["sent", "send", entry => `the request for ${title(entry)} again`],
  finish_title_request: ["marked", "mark", entry => `the request for ${title(entry)} as added`],
  remove_title_request: ["removed", "remove", entry => `the request for ${title(entry)}`],
  allow_title_requests: ["turned on", "turn on", plain("requests for movies and shows")],
  stop_title_requests: ["turned off", "turn off", plain("requests for movies and shows")],
  set_title_requests: ["changed", "change", plain("whether people can ask for movies and shows")],
  link_request_service: ["linked", "link", entry => text(entry, "title") ?? "Radarr or Sonarr"],
  unlink_request_service: ["unlinked", "unlink", entry => text(entry, "title") ?? "Radarr or Sonarr"],

  // Watching
  start_playback: ["started", "start", title],
  end_playback_session: ["finished", "finish", title],
  report_playback_progress: ["was watching", "watch", title],
  seek_playback_session: ["skipped", "skip", entry => `to another part of ${title(entry)}`],
  set_playback_bookmark_position: ["saved", "save", entry => `their place in ${title(entry)}`],
  stop_stream: ["stopped", "stop", entry => `${entry.targetName ?? "someone"}’s stream${entry.resourceName ? ` of ${entry.resourceName}` : ""}`],
  create_playlist: ["made", "make", named("playlist")],
  update_playlist: ["changed", "change", named("playlist")],
  delete_playlist: ["deleted", "delete", named("playlist")],
  add_playlist_items: ["added", "add", entry => `titles to ${named("playlist")(entry)}`],
  remove_playlist_items: ["removed", "remove", entry => `titles from ${named("playlist")(entry)}`],
  move_playlist_item: ["reordered", "reorder", named("playlist")],
  upsert_playlist_share: ["shared", "share", named("playlist")],
  remove_playlist_share: ["stopped sharing", "stop sharing", named("playlist")],

  // Server
  run_job_now: ["started", "start", task],
  cancel_job_run: ["stopped", "stop", task],
  enable_job: ["turned on", "turn on", task],
  disable_job: ["turned off", "turn off", task],
  defer_job: ["postponed", "postpone", task],
  clear_job_deferral: ["stopped postponing", "stop postponing", task],
  set_job_schedule: ["changed", "change", entry => `when ${task(entry)} runs`],
  prune_event_log: ["cleared", "clear", plain("old activity")],
  revalidate_hardware_acceleration: ["checked", "check", plain("the graphics hardware again")],
  set_hardware_acceleration_policy: ["changed", "change", plain("the video conversion settings")],
  configure_remote_access: ["changed", "change", plain("remote access")],
  set_server_access_policy: ["changed", "change", plain("who can join this server")],
  set_tmdb_api_key: ["changed", "change", plain("the TMDB key")],
  rotate_jwt_signing_key: ["renewed", "renew", plain("this server’s sign-in keys")],
  rotate_server_credentials: ["renewed", "renew", plain("this server’s sign-in keys, which signed everyone out")],
  save_display_preferences: ["changed", "change", plain("how their lists look")],
  backup_created: ["made", "make", plain("a backup")],
  backup_deleted: ["deleted", "delete", plain("a backup")],
  backup_downloaded: ["downloaded", "download", plain("a backup")],
  backup_uploaded: ["uploaded", "upload", plain("a backup")],
  backup_settings_changed: ["changed", "change", plain("the backup schedule")],
  restore_requested: ["started", "start", plain("restoring a backup")],
  server_restored: ["restored", "restore", plain("this server from a backup")],
};

function who(entry: ActivityEntry): string {
  if (entry.actor.isSystem) return entry.origin === "CLI" ? "Someone using the server’s command line" : "VOLT";
  return entry.actorName ?? "Someone";
}

const failedSignIns: Record<string, string> = {
  invalid_credentials: "The username or password was wrong.",
  user_disabled: "The account is turned off.",
  remote_access_denied: "The account can’t be used away from home.",
  max_active_sessions_exceeded: "The account is signed in on too many devices.",
};

function special(entry: ActivityEntry, actor: string): string | null {
  switch (entry.action) {
    case "sign_in": {
      const on = entry.deviceName ? ` on ${entry.deviceName}` : "";
      return `${actor} signed in${on}${text(entry, "authentication_method") === "quick_connect" ? " with a code" : ""}.`;
    }
    case "sign_in_failed": {
      const name = text(entry, "attempted_username");
      return `Someone couldn’t sign in${name ? ` as ${name}` : ""}.`;
    }
    case "refresh_failed": return "An old sign-in had expired.";
    case "accept_invite": return `${person(entry)} joined with an invite.`;
    case "create_account": return `${person(entry)} created an account.`;
    case "request_client_authorization": return `${device(entry)} asked to connect.`;
    case "approve_client": return text(entry, "automatic") ? `VOLT let ${device(entry)} connect automatically.` : null;
    case "restore_failed": return "Restoring a backup didn’t work.";
    case "set_user_role": {
      const next = text(entry, "next_role");
      return next && entry.outcome === "SUCCEEDED" ? `${actor} made ${person(entry)} ${roleNames[next] ?? next}.` : null;
    }
    case "set_user_disabled":
      return entry.outcome === "SUCCEEDED" ? `${actor} turned ${theirs("account")(entry)} ${isOn(entry, "disabled") ? "off" : "on"}.` : null;
    case "update_library_root_enabled":
      return `${actor} turned ${library(entry)} ${isOn(entry, "enabled") ? "on" : "off"}.`;
    case "rename_library_root": {
      const before = text(entry, "previous_name");
      return before ? `${actor} renamed the library ${before} to ${text(entry, "name") ?? "something else"}.` : null;
    }
    case "set_device_custom_name": {
      const name = text(entry, "custom_name");
      return name ? `${actor} named a device ${name}.` : `${actor} cleared a device’s name.`;
    }
    case "set_user_item_favorite":
      return `${actor} ${isOn(entry, "is_favorite") ? "added" : "removed"} ${title(entry)} ${isOn(entry, "is_favorite") ? "to" : "from"} their list.`;
    case "set_user_item_played":
      return `${actor} marked ${title(entry)} as ${isOn(entry, "played") ? "watched" : "not watched"}.`;
    case "set_user_item_rating": {
      const rated = entry.summaryJson?.personal_rating != null;
      return `${actor} ${rated ? "rated" : "removed their rating of"} ${title(entry)}.`;
    }
    default: return null;
  }
}

/** Only used by actions this page doesn't know yet, so a newer server still reads sensibly. */
const spelledOut = (action: string) => action.replace(/^.*\./, "").replaceAll("_", " ").trim();

/** One sentence for people, never a code. */
export function activitySentence(entry: ActivityEntry): string {
  const actor = who(entry);
  if (entry.outcome === "DENIED") {
    const action = (text(entry, "attempted_action") ?? entry.action).replace(/_with_action$/, "");
    const phrase = phrases[action];
    // The subject isn't recorded when someone is turned away, so don't guess at it.
    if (!phrase || !entry.resource) return `${actor} tried to do something they aren’t allowed to do.`;
    return `${actor} tried to ${[phrase[1], phrase[2]?.(entry)].filter(Boolean).join(" ")}, but wasn’t allowed to.`;
  }
  const sentence = special(entry, actor);
  if (sentence) return sentence;
  const phrase = phrases[entry.action];
  if (!phrase) return `${actor}: ${spelledOut(entry.action)}.`;
  const object = phrase[2]?.(entry);
  if (entry.outcome === "FAILED") return `${actor} couldn’t ${[phrase[1], object].filter(Boolean).join(" ")}.`;
  return `${[actor, phrase[0], object].filter(Boolean).join(" ")}.`;
}

/** Extra words worth reading without opening the details. */
export function activityNote(entry: ActivityEntry): string | null {
  if (entry.action === "stop_stream") {
    const message = text(entry, "message");
    return message ? `Message: “${message}”` : null;
  }
  if (entry.action === "sign_in_failed") return failedSignIns[text(entry, "reason_code") ?? ""] ?? null;
  return null;
}
