import { msg, t } from "@volt/web-foundation";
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

/**
 * What happened, and the same thing as something a person tries to do. Both are whole
 * phrases, because the words around a name change with the action in other languages.
 */
type Phrase = [done: string, action: string];

const text = (entry: ActivityEntry, key: string): string | null => {
  const value = entry.summaryJson?.[key];
  return typeof value === "string" && value.trim() ? value : null;
};
const isOn = (entry: ActivityEntry, key: string) => entry.summaryJson?.[key] === true;
const own = (entry: ActivityEntry) => entry.resource?.kind === "user" && entry.resource.id === entry.actor.userId;

function taskName(entry: ActivityEntry): string | null {
  const id = text(entry, "job_id") ?? entry.resource?.id;
  if (!id) return null;
  if (id.startsWith("library.scan_root.")) return t("Library scan");
  return taskWording({ id, displayName: "", description: null }).name || null;
}

/** The names a sentence can mention. */
function names(entry: ActivityEntry) {
  const unknown = t("(name unknown)");
  return {
    who: who(entry),
    person: (entry.resource?.kind === "user" ? entry.resourceName : entry.targetName) ?? text(entry, "display_name") ?? text(entry, "username") ?? t("someone"),
    library: text(entry, "name") ?? entry.resourceName ?? unknown,
    title: entry.resourceName ?? text(entry, "title") ?? t("a title that is no longer here"),
    device: text(entry, "name") ?? text(entry, "custom_name") ?? entry.resourceName ?? t("a device"),
    name: entry.resourceName ?? text(entry, "name") ?? unknown,
    task: taskName(entry) ?? unknown,
  };
}

const phrases: Record<string, Phrase> = {
  // People
  bootstrap_owner: [msg("{who} created the owner account for {person}."), msg("create the owner account for {person}")],
  create_user: [msg("{who} added {person} as a new person."), msg("add {person} as a new person")],
  set_user_display_name: [msg("{who} changed {person}’s display name."), msg("change {person}’s display name")],
  set_user_name: [msg("{who} changed {person}’s username."), msg("change {person}’s username")],
  set_user_policy: [msg("{who} changed what {person} can do."), msg("change what {person} can do")],
  set_user_library_access: [msg("{who} changed which libraries {person} can see."), msg("change which libraries {person} can see")],
  set_user_password: [msg("{who} set a new password for {person}."), msg("set a new password for {person}")],
  set_account_profile: [msg("{who} changed {person}’s profile settings."), msg("change {person}’s profile settings")],
  delete_user: [msg("{who} removed {person}."), msg("remove {person}")],
  grant_global_entitlement: [msg("{who} gave {person} a new permission."), msg("give {person} a new permission")],
  grant_scoped_entitlement: [msg("{who} gave {person} a new permission."), msg("give {person} a new permission")],
  set_user_role: [msg("{who} changed {person}’s role."), msg("change {person}’s role")],
  set_user_disabled: [msg("{who} turned {person}’s account on or off."), msg("turn {person}’s account on or off")],
  transfer_ownership: [msg("{who} handed this server over to a new owner."), msg("hand this server over to a new owner")],
  create_invite_link: [msg("{who} made an invite link."), msg("make an invite link")],
  create_password_reset_link: [msg("{who} made a password reset link."), msg("make a password reset link")],
  delete_account_link: [msg("{who} cancelled an invite or reset link."), msg("cancel an invite or reset link")],
  connect_single_sign_on: [msg("{who} connected {person}’s single sign-on."), msg("connect {person}’s single sign-on")],
  disconnect_single_sign_on: [msg("{who} disconnected {person}’s single sign-on."), msg("disconnect {person}’s single sign-on")],

  // Sign-ins and devices
  sign_out: [msg("{who} signed out."), msg("sign out")],
  refresh_session: [msg("{who} stayed signed in."), msg("stay signed in")],
  change_my_password: [msg("{who} changed their password."), msg("change their password")],
  reset_password_with_link: [msg("{who} reset {person}’s password."), msg("reset {person}’s password")],
  recover_authenticator: [msg("{who} turned off {person}’s two-step sign-in."), msg("turn off {person}’s two-step sign-in")],
  revoke_user_sessions: [msg("{who} signed {person} out on every device."), msg("sign {person} out on every device")],
  approve_client: [msg("{who} allowed {device} to connect."), msg("allow {device} to connect")],
  deny_client: [msg("{who} refused to let {device} connect."), msg("refuse to let {device} connect")],
  revoke_client: [msg("{who} blocked {device}."), msg("block {device}")],
  rename_current_device: [msg("{who} renamed their device to {device}."), msg("rename their device to {device}")],
  delete_device: [msg("{who} removed the device {device}."), msg("remove the device {device}")],
  update_device_capabilities: [msg("{who} updated what their device can play."), msg("update what their device can play")],

  // Libraries and titles
  add_library_root: [msg("{who} added the library {library}."), msg("add the library {library}")],
  configure_library_root: [msg("{who} set up the library {library}."), msg("set up the library {library}")],
  remove_library_root: [msg("{who} removed the library {library}."), msg("remove the library {library}")],
  remove_library_root_path: [msg("{who} removed a folder from the library {library}."), msg("remove a folder from the library {library}")],
  update_library_root_path: [msg("{who} changed the folder of the library {library}."), msg("change the folder of the library {library}")],
  update_library_root_collection_type: [msg("{who} changed the type of the library {library}."), msg("change the type of the library {library}")],
  scan_library_root: [msg("{who} scanned the library {library}."), msg("scan the library {library}")],
  probe_pending_library_sources: [msg("{who} checked new files."), msg("check new files")],
  resolve_pending_library_metadata: [msg("{who} matched new titles."), msg("match new titles")],
  derive_pending_subtitle_artifacts: [msg("{who} prepared subtitles."), msg("prepare subtitles")],
  derive_pending_seek_artifacts: [msg("{who} prepared fast seeking."), msg("prepare fast seeking")],
  derive_pending_trickplay_artifacts: [msg("{who} made preview pictures."), msg("make preview pictures")],
  update_movie_metadata: [msg("{who} edited the details for {title}."), msg("edit the details for {title}")],
  update_series_metadata: [msg("{who} edited the details for {title}."), msg("edit the details for {title}")],
  update_season_metadata: [msg("{who} edited the details for {title}."), msg("edit the details for {title}")],
  update_episode_metadata: [msg("{who} edited the details for {title}."), msg("edit the details for {title}")],
  set_movie_primary_artwork: [msg("{who} changed the poster for {title}."), msg("change the poster for {title}")],
  set_series_primary_artwork: [msg("{who} changed the poster for {title}."), msg("change the poster for {title}")],
  delete_movie_primary_artwork: [msg("{who} removed the poster for {title}."), msg("remove the poster for {title}")],
  delete_series_primary_artwork: [msg("{who} removed the poster for {title}."), msg("remove the poster for {title}")],
  match_title: [msg("{who} changed the match for {title}."), msg("change the match for {title}")],
  reset_title_match: [msg("{who} reset the match for {title}."), msg("reset the match for {title}")],
  upload_subtitle: [msg("{who} added subtitles to {title}."), msg("add subtitles to {title}")],
  delete_subtitle_artifact: [msg("{who} removed subtitles from {title}."), msg("remove subtitles from {title}")],
  create_collection: [msg("{who} made the collection {name}."), msg("make the collection {name}")],
  rename_collection: [msg("{who} renamed the collection {name}."), msg("rename the collection {name}")],
  delete_collection: [msg("{who} deleted the collection {name}."), msg("delete the collection {name}")],
  add_collection_items: [msg("{who} added titles to the collection {name}."), msg("add titles to the collection {name}")],
  remove_collection_items: [msg("{who} removed titles from the collection {name}."), msg("remove titles from the collection {name}")],

  // Watching
  start_playback: [msg("{who} started {title}."), msg("start {title}")],
  end_playback_session: [msg("{who} finished {title}."), msg("finish {title}")],
  report_playback_progress: [msg("{who} was watching {title}."), msg("watch {title}")],
  seek_playback_session: [msg("{who} skipped to another part of {title}."), msg("skip to another part of {title}")],
  set_playback_bookmark_position: [msg("{who} saved their place in {title}."), msg("save their place in {title}")],
  stop_stream: [msg("{who} stopped {person}’s stream of {title}."), msg("stop {person}’s stream of {title}")],
  create_playlist: [msg("{who} made the playlist {name}."), msg("make the playlist {name}")],
  update_playlist: [msg("{who} changed the playlist {name}."), msg("change the playlist {name}")],
  delete_playlist: [msg("{who} deleted the playlist {name}."), msg("delete the playlist {name}")],
  add_playlist_items: [msg("{who} added titles to the playlist {name}."), msg("add titles to the playlist {name}")],
  remove_playlist_items: [msg("{who} removed titles from the playlist {name}."), msg("remove titles from the playlist {name}")],
  move_playlist_item: [msg("{who} reordered the playlist {name}."), msg("reorder the playlist {name}")],
  upsert_playlist_share: [msg("{who} shared the playlist {name}."), msg("share the playlist {name}")],
  remove_playlist_share: [msg("{who} stopped sharing the playlist {name}."), msg("stop sharing the playlist {name}")],

  // Server
  run_job_now: [msg("{who} started the task “{task}”."), msg("start the task “{task}”")],
  cancel_job_run: [msg("{who} stopped the task “{task}”."), msg("stop the task “{task}”")],
  enable_job: [msg("{who} turned on the task “{task}”."), msg("turn on the task “{task}”")],
  disable_job: [msg("{who} turned off the task “{task}”."), msg("turn off the task “{task}”")],
  defer_job: [msg("{who} postponed the task “{task}”."), msg("postpone the task “{task}”")],
  clear_job_deferral: [msg("{who} stopped postponing the task “{task}”."), msg("stop postponing the task “{task}”")],
  set_job_schedule: [msg("{who} changed when the task “{task}” runs."), msg("change when the task “{task}” runs")],
  prune_event_log: [msg("{who} cleared old activity."), msg("clear old activity")],
  revalidate_hardware_acceleration: [msg("{who} checked the graphics hardware again."), msg("check the graphics hardware again")],
  set_hardware_acceleration_policy: [msg("{who} changed the video conversion settings."), msg("change the video conversion settings")],
  configure_remote_access: [msg("{who} changed remote access."), msg("change remote access")],
  set_server_access_policy: [msg("{who} changed who can join this server."), msg("change who can join this server")],
  single_sign_on_updated: [msg("{who} changed single sign-on."), msg("change single sign-on")],
  single_sign_on_removed: [msg("{who} removed single sign-on."), msg("remove single sign-on")],
  set_tmdb_api_key: [msg("{who} changed the TMDB key."), msg("change the TMDB key")],
  rotate_jwt_signing_key: [msg("{who} renewed this server’s sign-in keys."), msg("renew this server’s sign-in keys")],
  rotate_server_credentials: [msg("{who} renewed this server’s sign-in keys, which signed everyone out."), msg("renew this server’s sign-in keys, which signs everyone out")],
  plugin_installed: [msg("{who} installed the plugin {name}."), msg("install the plugin {name}")],
  plugin_updated: [msg("{who} updated the plugin {name}."), msg("update the plugin {name}")],
  plugin_turned_on: [msg("{who} turned on the plugin {name}."), msg("turn on the plugin {name}")],
  plugin_turned_off: [msg("{who} turned off the plugin {name}."), msg("turn off the plugin {name}")],
  plugin_removed: [msg("{who} removed the plugin {name}."), msg("remove the plugin {name}")],
  save_display_preferences: [msg("{who} changed how their lists look."), msg("change how their lists look")],
  backup_created: [msg("{who} made a backup."), msg("make a backup")],
  backup_deleted: [msg("{who} deleted a backup."), msg("delete a backup")],
  backup_downloaded: [msg("{who} downloaded a backup."), msg("download a backup")],
  backup_uploaded: [msg("{who} uploaded a backup."), msg("upload a backup")],
  backup_settings_changed: [msg("{who} changed the backup schedule."), msg("change the backup schedule")],
  restore_requested: [msg("{who} started restoring a backup."), msg("start restoring a backup")],
  server_restored: [msg("{who} restored this server from a backup."), msg("restore this server from a backup")],
};

/** The same, for people who change their own account. */
const ownPhrases: Record<string, Phrase> = {
  set_user_display_name: [msg("{who} changed their display name."), msg("change their display name")],
  set_user_name: [msg("{who} changed their username."), msg("change their username")],
  set_user_policy: [msg("{who} changed what they can do."), msg("change what they can do")],
  set_user_library_access: [msg("{who} changed which libraries they can see."), msg("change which libraries they can see")],
  set_user_password: [msg("{who} changed their password."), msg("change their password")],
  set_account_profile: [msg("{who} changed their profile settings."), msg("change their profile settings")],
  delete_user: [msg("{who} removed their own account."), msg("remove their own account")],
  reset_password_with_link: [msg("{who} reset their password."), msg("reset their password")],
  recover_authenticator: [msg("{who} turned off their two-step sign-in."), msg("turn off their two-step sign-in")],
  revoke_user_sessions: [msg("{who} signed out on every device."), msg("sign out on every device")],
  connect_single_sign_on: [msg("{who} connected their single sign-on."), msg("connect their single sign-on")],
  disconnect_single_sign_on: [msg("{who} disconnected their single sign-on."), msg("disconnect their single sign-on")],
};

const roleSentences: Record<string, string> = {
  admin: msg("{who} made {person} an admin."), user: msg("{who} made {person} a user."), owner: msg("{who} made {person} the owner."),
};

function who(entry: ActivityEntry): string {
  if (entry.actor.isSystem) return entry.origin === "CLI" ? t("Someone using the server’s command line") : "VOLT";
  return entry.actorName ?? t("Someone");
}

const failedSignIns: Record<string, string> = {
  invalid_credentials: msg("The username or password was wrong."),
  user_disabled: msg("The account is turned off."),
  remote_access_denied: msg("The account can’t be used away from home."),
  max_active_sessions_exceeded: msg("The account is signed in on too many devices."),
  not_connected: msg("They used single sign-on, and that account isn’t connected to one here."),
};

function special(entry: ActivityEntry): string | null {
  const values = names(entry);
  const succeeded = entry.outcome === "SUCCEEDED";
  switch (entry.action) {
    case "sign_in": {
      const withCode = text(entry, "authentication_method") === "quick_connect";
      const signIn = { ...values, device: entry.deviceName ?? "" };
      if (text(entry, "authentication_method") === "single_sign_on") {
        return entry.deviceName ? t("{who} signed in on {device} with single sign-on.", signIn) : t("{who} signed in with single sign-on.", signIn);
      }
      if (entry.deviceName) return withCode ? t("{who} signed in on {device} with a code.", signIn) : t("{who} signed in on {device}.", signIn);
      return withCode ? t("{who} signed in with a code.", signIn) : t("{who} signed in.", signIn);
    }
    case "sign_in_failed": {
      const name = text(entry, "attempted_username");
      return name ? t("Someone couldn’t sign in as {name}.", { name }) : t("Someone couldn’t sign in.");
    }
    case "refresh_failed": return t("An old sign-in had expired.");
    case "accept_invite": return t("{person} joined with an invite.", values);
    case "join_with_single_sign_on": return t("{person} joined with single sign-on.", values);
    case "create_account": return t("{person} created an account.", values);
    case "request_client_authorization": return t("{device} asked to connect.", values);
    case "approve_client": return text(entry, "automatic") ? t("VOLT let {device} connect automatically.", values) : null;
    case "restore_failed": return t("Restoring a backup didn’t work.");
    case "set_user_role": {
      const sentence = roleSentences[text(entry, "next_role") ?? ""];
      return sentence && succeeded ? t(sentence, values) : null;
    }
    case "set_user_disabled":
      if (!succeeded) return null;
      return isOn(entry, "disabled") ? t("{who} turned {person}’s account off.", values) : t("{who} turned {person}’s account on.", values);
    case "revoke_user_sessions":
      if (!succeeded || !text(entry, "except_session_id")) return null;
      return own(entry) ? t("{who} signed out on their other devices.", values) : t("{who} signed {person} out on their other devices.", values);
    case "stop_stream":
      if (!succeeded || entry.resourceName) return null;
      return t("{who} stopped {person}’s stream.", values);
    case "update_library_root_enabled":
      return isOn(entry, "enabled") ? t("{who} turned the library {library} on.", values) : t("{who} turned the library {library} off.", values);
    case "rename_library_root": {
      const before = text(entry, "previous_name");
      return before ? t("{who} renamed the library {before} to {library}.", { ...values, before }) : null;
    }
    case "set_device_custom_name": {
      const name = text(entry, "custom_name");
      return name ? t("{who} named a device {name}.", { ...values, name }) : t("{who} cleared a device’s name.", values);
    }
    case "set_user_item_favorite":
      return isOn(entry, "is_favorite") ? t("{who} added {title} to their list.", values) : t("{who} removed {title} from their list.", values);
    case "set_user_item_played":
      return isOn(entry, "played") ? t("{who} marked {title} as watched.", values) : t("{who} marked {title} as not watched.", values);
    case "set_user_item_rating":
      return entry.summaryJson?.personal_rating != null ? t("{who} rated {title}.", values) : t("{who} removed their rating of {title}.", values);
    default: return null;
  }
}

/** Only used by actions this page doesn't know yet, so a newer server still reads sensibly. */
const spelledOut = (action: string) => action.replace(/^.*\./, "").replaceAll("_", " ").trim();

/** One sentence for people, never a code. */
export function activitySentence(entry: ActivityEntry): string {
  const values = names(entry);
  if (entry.outcome === "DENIED") {
    const action = (text(entry, "attempted_action") ?? entry.action).replace(/_with_action$/, "");
    const phrase = (own(entry) && ownPhrases[action]) || phrases[action];
    // The subject isn't recorded when someone is turned away, so don't guess at it.
    if (!phrase || !entry.resource) return t("{who} tried to do something they aren’t allowed to do.", values);
    return t("{who} tried to {action}, but wasn’t allowed to.", { ...values, action: t(phrase[1], values) });
  }
  const sentence = special(entry);
  if (sentence) return sentence;
  const phrase = (own(entry) && ownPhrases[entry.action]) || phrases[entry.action];
  if (!phrase) return `${values.who}: ${spelledOut(entry.action)}.`;
  if (entry.outcome === "FAILED") return t("{who} couldn’t {action}.", { ...values, action: t(phrase[1], values) });
  return t(phrase[0], values);
}

/** Extra words worth reading without opening the details. */
export function activityNote(entry: ActivityEntry): string | null {
  if (entry.action === "stop_stream") {
    const message = text(entry, "message");
    return message ? t("Message: “{message}”", { message }) : null;
  }
  const reason = entry.action === "sign_in_failed" && failedSignIns[text(entry, "reason_code") ?? ""];
  return reason ? t(reason) : null;
}
