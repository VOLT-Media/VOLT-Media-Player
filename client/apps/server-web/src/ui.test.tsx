import { describe, expect, it } from "vitest";
import { formatTimestamp } from "./ui";

describe("server timestamps", () => {
  it("formats GraphQL 64-bit decimal strings the same as numeric timestamps", () => {
    const timestamp = 1790000000123;
    expect(formatTimestamp(String(timestamp))).toBe(formatTimestamp(timestamp));
    expect(formatTimestamp(String(timestamp))).not.toBe("Invalid Date");
  });

  it("keeps the Unix epoch valid and handles missing or malformed timestamps", () => {
    expect(formatTimestamp(0)).toBe(new Date(0).toLocaleString());
    for (const value of [null, undefined, "", "broken", Infinity]) {
      expect(formatTimestamp(value)).toBe("Not available");
    }
  });
});
