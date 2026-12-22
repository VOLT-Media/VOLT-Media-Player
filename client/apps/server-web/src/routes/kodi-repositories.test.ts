import { expect, it } from "vitest";
import { strToU8, zipSync } from "fflate";
import { readRepository, repositoryLink } from "./kodi-repositories";

it("sends pasted repository links to the server unchanged", () => {
  expect(repositoryLink("  https://example.org/repo/  ")).toBe("https://example.org/repo/");
  expect(() => repositoryLink("http://example.org/")).toThrow("https://");
  expect(() => repositoryLink("example.org")).toThrow("full repository link");
  expect(() => repositoryLink("https://user:pass@example.org/")).toThrow("https://");
});

it("reads the manifest from a repository ZIP chosen on this device", () => {
  const manifest = '<addon id="repository.example"/>';
  expect(readRepository(zipSync({"repository.example/addon.xml": new Uint8Array(strToU8(manifest))}))).toBe(manifest);
});

it("rejects video package ZIPs at the repository importer", () => {
  expect(() => readRepository(zipSync({"plugin.video.example/addon.xml":strToU8("<addon/>")})))
    .toThrow("repository manifest");
});
