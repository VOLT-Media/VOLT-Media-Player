import { describe, expect, it } from "vitest";

import { dataDomainsForTopic } from "@volt/web-foundation";

describe("dataDomainsForTopic", () => {
  it("maps artifact lifecycle topics to the artifact domain", () => {
    expect(dataDomainsForTopic("library.subtitle_artifact_uploaded")).toEqual([
      "artifacts",
      "library",
      "audit",
    ]);
  });

  it("maps artifact derivation topics to the artifact domain", () => {
    expect(dataDomainsForTopic("library.seek_artifacts_derived")).toEqual([
      "artifacts",
      "library",
      "audit",
    ]);
  });

  it("keeps generic library topics scoped to library state", () => {
    expect(dataDomainsForTopic("library.metadata_resolved")).toEqual([
      "library",
      "audit",
    ]);
  });
});
