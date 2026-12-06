import { afterEach, expect, it, vi } from "vitest";
import { strToU8, zipSync } from "fflate";
import { manifestFromAddress, readRepository } from "./kodi-repositories";

afterEach(() => vi.unstubAllGlobals());

it("adds the Team Crew source without a browser download", async () => {
  const fetch = vi.fn();
  vi.stubGlobal("fetch", fetch);
  const xml = await manifestFromAddress("https://team-crew.github.io");
  expect(xml).toContain('id="repository.thecrew"');
  expect(xml).toContain("thecrewwh/zips/master/matrix/_zip/addons.xml");
  expect(fetch).not.toHaveBeenCalled();
});

it("imports a repository linked by a Kodi source page", async () => {
  const manifest = '<addon id="repository.thecrew"/>';
  const zip = zipSync({"repository.thecrew/addon.xml":new Uint8Array(strToU8(manifest))});
  const download = vi.fn()
    .mockResolvedValueOnce(new Response('<a href="repository.thecrew-0.3.8.zip">The Crew</a>'))
    .mockResolvedValueOnce(new Response(new Uint8Array(zip)));
  vi.stubGlobal("fetch", download);
  expect(await manifestFromAddress("https://example.org/")).toBe(manifest);
  expect(download.mock.calls.map(call => call[0].href)).toEqual([
    "https://example.org/", "https://example.org/repository.thecrew-0.3.8.zip"]);
});

it("rejects video package ZIPs at the repository importer", () => {
  expect(() => readRepository(zipSync({"plugin.video.example/addon.xml":strToU8("<addon/>")})))
    .toThrow("repository manifest");
});
