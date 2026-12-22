import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, sep } from "node:path";
import test from "node:test";
import { gunzipSync } from "node:zlib";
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

test("writes an LG package the way LG's own tool does", () => {
  const output = join(folder, "webos-package"), bytes = readFileSync(packageApp("webos", output)), members = {};
  assert.equal(bytes.toString("latin1", 0, 8), "!<arch>\n");
  for (let at = 8; at < bytes.length;) {
    const size = Number(bytes.toString("latin1", at + 48, at + 58));
    assert.equal(bytes.toString("latin1", at + 58, at + 60), "`\n");
    members[bytes.toString("latin1", at, at + 16).trim()] = bytes.subarray(at + 60, at + 60 + size);
    at += 60 + size + size % 2;
  }
  assert.deepEqual(Object.keys(members), ["debian-binary", "control.tar.gz", "data.tar.gz"]);
  assert.equal(members["debian-binary"].toString(), "2.0\n");
  const untar = packed => {
    const tar = gunzipSync(packed), files = {};
    for (let at = 0; tar[at];) {
      const header = Buffer.from(tar.subarray(at, at + 512)), field = (from, to) => header.toString("latin1", from, to).split("\0")[0].trim();
      const checksum = parseInt(field(148, 156), 8), size = parseInt(field(124, 136), 8), name = field(0, 100);
      assert.equal(header.fill(" ", 148, 156).reduce((sum, byte) => sum + byte, 0), checksum, name);
      const above = name.replace(/[^/]+\/?$/, "");
      assert.ok(!above || above in files, `${name} comes after its folder`);
      files[name] = tar.subarray(at + 512, at + 512 + size);
      at += 512 + Math.ceil(size / 512) * 512;
    }
    return files;
  };
  const control = untar(members["control.tar.gz"]).control.toString();
  for (const line of ["Package: app.volt.media.tv", `Version: ${appVersion()}`, "Architecture: all", "webOS-Package-Format-Version: 2"]) assert.ok(control.includes(`${line}\n`), line);
  const files = untar(members["data.tar.gz"]), app = "usr/palm/applications/app.volt.media.tv/";
  assert.deepEqual(JSON.parse(files["usr/palm/packages/app.volt.media.tv/packageinfo.json"]), { id: "app.volt.media.tv", version: appVersion(), app: "app.volt.media.tv" });
  const staged = readdirSync(join(output, "app"), { recursive: true, withFileTypes: true }).filter(entry => entry.isFile()).map(entry => join(entry.parentPath, entry.name));
  for (const path of staged) assert.ok(files[app + relative(join(output, "app"), path).split(sep).join("/")]?.equals(readFileSync(path)), path);
  assert.equal(Object.keys(files).filter(name => name.startsWith(app) && !name.endsWith("/")).length, staged.length);
});

test("makes a folder to host for VIDAA, and never overwrites one", () => {
  const app = packageApp("vidaa", join(folder, "vidaa"));
  assert.ok(readdirSync(app).includes("index.html"));
  assert.throws(() => packageApp("vidaa", join(folder, "vidaa")), /new output folder/);
  assert.throws(() => packageApp("roku", join(folder, "roku")), /Choose/);
});
