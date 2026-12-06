export type DataDomain =
  | "identity"
  | "sessions"
  | "devices"
  | "audit"
  | "library"
  | "playback"
  | "personalization"
  | "collections"
  | "playlists"
  | "artifacts"
  | "artwork"
  | "jobs"
  | "operations"
  | "search";

const ARTIFACT_EVENT_TOPICS = new Set([
  "library.subtitle_artifacts_derived",
  "library.subtitle_artifact_uploaded",
  "library.subtitle_artifact_deleted",
  "library.seek_artifacts_derived",
  "library.trickplay_artifacts_derived",
]);

export function dataDomainsForTopic(topic: string): DataDomain[] {
  if (topic === "identity.profile_settings_updated") return ["identity", "sessions", "library", "personalization", "playback", "audit"];
  if (topic.startsWith("identity.")) {
    return ["identity", "sessions", "audit"];
  }
  if (topic.startsWith("device.")) {
    return ["devices", "sessions", "audit"];
  }
  if (ARTIFACT_EVENT_TOPICS.has(topic)) {
    return ["artifacts", "library", "audit"];
  }
  if (topic.startsWith("library.")) {
    return ["library", "audit"];
  }
  if (topic === "playback.bookmark_updated") {
    return ["playback", "personalization", "audit"];
  }
  if (topic.startsWith("playback.")) {
    return ["playback", "audit"];
  }
  if (topic.startsWith("personalization.")) {
    return ["personalization", "audit"];
  }
  if (topic.startsWith("collections.")) {
    return ["collections", "library", "audit"];
  }
  if (topic.startsWith("playlists.")) {
    return ["playlists", "library", "audit"];
  }
  if (topic.startsWith("artwork.")) {
    return ["artwork", "library", "audit"];
  }
  if (topic.startsWith("jobs.")) {
    return ["jobs", "operations", "audit"];
  }
  if (topic.startsWith("operations.")) {
    return ["operations", "audit"];
  }
  if (topic.startsWith("search.")) {
    return ["search"];
  }
  if (topic.startsWith("security.")) {
    return ["audit"];
  }
  return [];
}

export function invalidationScopesForTopic(topic: string): string[] {
  return dataDomainsForTopic(topic);
}
