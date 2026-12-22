// Downloads the pinned EmulatorJS release and its cores from npm into
// public/emulatorjs so the player build ships the emulator for offline use.
// Each core has its own licence, and some are not open source: update
// packaging/licenses/components.json when you change this list.
// VOLT never downloads or ships ROMs or BIOS files.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const VERSION = "4.2.3";
const REGISTRY = (process.env.npm_config_registry || "https://registry.npmjs.org/").replace(/\/?$/, "/");
// sha512 integrity from the npm registry for each pinned package.
const PACKAGES = {
  emulatorjs: "sha512-7z3qaA4LwyurhuGvdMUDF9xJpEbxC3SNy9+E9tSaOsRo8FCS2QXam/0k/lc9kqHWRFIlLKWahNjPAStyL0rFnw==",
  "core-fceumm": "sha512-XX9Vv2N/hzp0TstNMCTSppEs+sg+1lpJpPdSDuRqIO/cwdt7dUcF+WjNX1yQJLRbP5+XwcNHZ6K4BKy8CJpndQ==",
  "core-snes9x": "sha512-JTe9Rv9eOuCkgkG4ILwuCZUqNcVI3m9ju1NHTTjridUlFgJSqL4DUqF/vLKN9olCpsqlJFfcCayAOoikJxefwA==",
  "core-gambatte": "sha512-Oq3AJL9SKnMsNAmtAP2eN934TQts3NHeaAe0z1BO9Lx/L3xDZKLpxL+XwgcSXIrl4Sx1oXxYEUwD7JjPEQ0DGg==",
  "core-mgba": "sha512-daiHzZQKEr+P9fra7j5YoEAXiyYUEtBhFQ8EAV/SeCtrkvqtayU7GQ9LYgoSgzkKSwsbNSskApqGuA9EGARYPA==",
  "core-mupen64plus_next": "sha512-HnnEXbOEpYxD7f2wUJQLxWUpEB0bT2kC56u5s7PLyj/xNI5ckQKka5+ay1QhU2fOv2BuPRwjjhlzmVJmk5e3hw==",
  "core-melonds": "sha512-IjsEBNLPPbqU2GSeWEoEkOgAonK3JEyzvoYR3ucgOXu6InzDNdfuA5kP/mMh3d6DwCUbOwfnqGZuZXMTyNE2wA==",
  "core-beetle_vb": "sha512-/e6qkA/spYw27qDmzxMiMW5ic36N5W1AVU3Qki8BTZGWKXDseZtNuV/zlPts9rwtTuH8k4+fsQLF+dHp905+/Q==",
  "core-genesis_plus_gx": "sha512-D1e2XA2CPRAjfr0JurpXJgR9dePxl/xHtaE8v1T9BqD9A3DLfobIFWsWU9jCFS4NfUxCvcLdTYdY/We3QzvcTw==",
  "core-pcsx_rearmed": "sha512-mMbl/NszCryFI15X5QniOqLNL7YGZ6tLP24gr5y1q2ekFOIbtc39BcVTMDEwRndNGovh2nPoCcMjB+W3fgQCog==",
  "core-mednafen_pce": "sha512-PwnQAKKxWT8m8dUscH4VX8jcClvgxgR/NkE6FxNE8qiRDyBH3Jze7+tF9+UdWLoJRBwssR5knd7o/Es9xIlU6A==",
  "core-stella2014": "sha512-bs5az26pMrM6jswhZ5YxBXLpIwclwfdnWVbaEpip7yjJFQHactL7KYH7hVLts0JWDnfEK2lNxh4zlTfI6HAHmQ==",
  "core-prosystem": "sha512-Dd+gkjtXzzO4vNRKh1AtwUL8iKveQgz3Oy+ENx7uUvpUYAoQc/UT5aDfKP5vwgJJOg6ErwDH1ShC0WW100YvZQ==",
  "core-handy": "sha512-miv2nSSVIIHFcGeEdeO7BpYKsljL1j+0an4BO7xw44s9iUp2PZnHiY1mHWUIOzf4o22VuiXd/TvHOKUGaEYMNw==",
  "core-mednafen_ngp": "sha512-q/BhrhIk1+yGQ8zXPHaRXMm7Bqgu+7RkRTwbnUSlH3E/ybj8npA3SOP8tvA8TK2ceZU2F5pWdDAwp3dzR3iikg==",
  "core-mednafen_wswan": "sha512-ePj0OoSTErXS171PCUsiZl3OrfPJVwupvRYFiMSzu6K2UaQjK3ESThWf8Rh1niJt1F1OQyjQENAeElSm0IcojQ==",
};
// Loaded in this order by EmulatorJS's own loader; joined into emulator.min.js.
const SCRIPTS = ["emulator.js", "nipplejs.js", "shaders.js", "storage.js", "gamepad.js", "GameManager.js", "socket.io.min.js", "compression.js"];

const here = dirname(fileURLToPath(import.meta.url));
const target = join(here, "..", "public", "emulatorjs");
const stamp = join(target, "VERSION");
const wanted = `${VERSION}\nno-update-check\nno-unrar\n${Object.keys(PACKAGES).sort().join("\n")}\n`;

if (existsSync(stamp) && readFileSync(stamp, "utf8") === wanted) {
  console.log(`EmulatorJS ${VERSION} already present`);
  process.exit(0);
}

async function download(name, integrity) {
  const url = `${REGISTRY}@emulatorjs/${name}/-/${name}-${VERSION}.tgz`;
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  const actual = "sha512-" + createHash("sha512").update(bytes).digest("base64");
  if (actual !== integrity) throw new Error(`${name}: integrity mismatch`);
  return bytes;
}

try {
  const work = mkdtempSync(join(tmpdir(), "volt-emulatorjs-"));
  const staging = join(work, "out");
  const data = join(staging, "data");
  mkdirSync(join(data, "cores", "reports"), { recursive: true });
  for (const [name, integrity] of Object.entries(PACKAGES)) {
    const archive = join(work, `${name}.tgz`);
    writeFileSync(archive, await download(name, integrity));
    const extracted = join(work, name);
    mkdirSync(extracted);
    execFileSync("tar", ["-xzf", archive, "-C", extracted]);
    const pkg = join(extracted, "package");
    if (name === "emulatorjs") {
      cpSync(join(pkg, "data"), data, { recursive: true });
      // unRAR is not open source, and VOLT's game libraries don't accept .rar files.
      for (const file of ["libunrar.js", "libunrar.wasm"]) rmSync(join(data, "compression", file));
      cpSync(join(pkg, "LICENSE"), join(staging, "LICENSE"));
    } else {
      for (const file of readdirSync(pkg).filter(file => file.endsWith(".data"))) cpSync(join(pkg, file), join(data, "cores", file));
      const reports = join(pkg, "reports");
      if (existsSync(reports)) cpSync(reports, join(data, "cores", "reports"), { recursive: true });
    }
  }
  // The npm package has no minified bundle; build one so the loader finds it
  // without falling back to debug mode (which disables core caching).
  // VOLT servers work offline, so skip EmulatorJS's online update check.
  const bundle = SCRIPTS.map(file => readFileSync(join(data, "src", file), "utf8")).join(";\n");
  const checkForUpdates = "checkForUpdates() {";
  if (!bundle.includes(checkForUpdates)) throw new Error("EmulatorJS update check not found; review the offline patch");
  writeFileSync(join(data, "emulator.min.js"), bundle.replace(checkForUpdates, `${checkForUpdates} return;`));
  cpSync(join(data, "emulator.css"), join(data, "emulator.min.css"));
  writeFileSync(join(staging, "VERSION"), wanted);
  rmSync(target, { recursive: true, force: true });
  mkdirSync(dirname(target), { recursive: true });
  cpSync(staging, target, { recursive: true });
  rmSync(work, { recursive: true, force: true });
  console.log(`EmulatorJS ${VERSION} with ${Object.keys(PACKAGES).length - 1} cores saved to public/emulatorjs`);
} catch (error) {
  console.error(`Could not download the bundled emulator: ${error.message}`);
  if (process.env.VOLT_REQUIRE_EMULATOR === "1") process.exit(1);
  console.error("Continuing without it; Games will show that the emulator is missing.");
}
