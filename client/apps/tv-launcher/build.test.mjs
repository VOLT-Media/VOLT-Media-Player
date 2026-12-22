import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { unzipSync } from "fflate";
import { appVersion, packageApp } from "./build.mjs";

const folder = mkdtempSync(join(tmpdir(), "volt-tv-"));
test.after(() => rmSync(folder, { recursive: true }));
const pngSize = bytes => [Buffer.from(bytes).readUInt32BE(16), Buffer.from(bytes).readUInt32BE(20)];

test("packs a Samsung app that may open the viewer's server", () => {
  const files = unzipSync(readFileSync(packageApp("tizen", join(folder, "tizen"))));
  const config = Buffer.from(files["config.xml"]).toString(), page = Buffer.from(files["index.html"]).toString();
  assert.ok(config.includes(` version="${appVersion()}"`));
  for (const needed of ["<tizen:allow-navigation>*<", "<tizen:content-security-policy>", 'origin="*"', "privilege/tv.inputdevice", "privilege/network.public"]) assert.ok(config.includes(needed), needed);
  assert.ok(page.includes('data-platform="tizen"') && page.includes("$WEBAPIS/webapis/webapis.js"));
  assert.ok(files["icon.png"] && files["volt-mark.svg"] && files["fonts/LICENSES.txt"]);
});

test("packs an LG app with the pictures LG asks for", () => {
  assert.match(packageApp("webos", join(folder, "webos")), /_all\.ipk$/);
  const app = join(folder, "webos/app"), info = JSON.parse(readFileSync(join(app, "appinfo.json"), "utf8"));
  assert.equal(info.version, appVersion());
  assert.equal(info.disableBackHistoryAPI, true);
  assert.ok(info.appDescription.length <= 60);
  assert.deepEqual(pngSize(readFileSync(join(app, info.icon))), [80, 80]);
  assert.deepEqual(pngSize(readFileSync(join(app, info.largeIcon))), [130, 130]);
  assert.deepEqual(pngSize(readFileSync(join(app, info.splashBackground))), [1920, 1080]);
  assert.ok(!readFileSync(join(app, "index.html"), "utf8").includes("$WEBAPIS"));
});

test("makes a folder to host for VIDAA, and never overwrites one", () => {
  const app = packageApp("vidaa", join(folder, "vidaa"));
  assert.ok(readdirSync(app).includes("index.html"));
  assert.throws(() => packageApp("vidaa", join(folder, "vidaa")), /new output folder/);
  assert.throws(() => packageApp("roku", join(folder, "roku")), /Choose/);
});
