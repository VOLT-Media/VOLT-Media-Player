import { spawn } from "node:child_process";
import { mkdir, rm, stat } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const scriptDir = dirname(fileURLToPath(import.meta.url));
const workspaceRoot = resolve(scriptDir, "../../../..");
const runtimeRoot = resolve(workspaceRoot, ".tmp/e2e/first-transcoded-movie");
const dataRoot = resolve(runtimeRoot, "data");
const libraryRoot = resolve(runtimeRoot, "library");
const searchRoot = resolve(runtimeRoot, "search");
const playbackRoot = resolve(runtimeRoot, "playback/hls");
const subtitleRoot = resolve(runtimeRoot, "artifacts/subtitles");
const webAssetRoot = resolve(workspaceRoot, "resources/web");
const playerAssetRoot = resolve(webAssetRoot, "player");
const adminAssetRoot = resolve(webAssetRoot, "admin");

await Promise.all([stat(playerAssetRoot), stat(adminAssetRoot)]).catch(() => {
  console.error(
    `Volt split web assets were not found under ${webAssetRoot}. Build them first with "cargo xtask web build".`,
  );
  process.exit(1);
});

// Only reset this test's isolated runtime directory, never the user's server.
if (dirname(runtimeRoot) !== resolve(workspaceRoot, ".tmp/e2e")) {
  throw new Error("Refusing to reset a runtime outside the e2e workspace");
}
await rm(runtimeRoot, { force: true, recursive: true });
await Promise.all([
  mkdir(dataRoot, { recursive: true }),
  mkdir(libraryRoot, { recursive: true }),
  mkdir(searchRoot, { recursive: true }),
  mkdir(playbackRoot, { recursive: true }),
  mkdir(subtitleRoot, { recursive: true }),
]);

const env = {
  ...process.env,
  // This isolated test must not enroll with or query a real metadata service.
  VOLT_SMG_BASE_URL: "",
  VOLT_DATABASE_PATH: resolve(dataRoot, "volt.sqlite3"),
  VOLT_SEARCH_DATA_DIR: searchRoot,
  VOLT_SEARCH_ENABLED: "false",
  VOLT_SUBTITLE_ARTIFACTS_DIR: subtitleRoot,
  VOLT_PLAYBACK_HLS_ROOT_DIR: playbackRoot,
  VOLT_WEB_ASSET_DIR: webAssetRoot,
};

const serverBinary = process.env.VOLT_E2E_SERVER_BINARY;
const serverArgs = ["serve", "--listen", "127.0.0.1:19180"];
const child = spawn(serverBinary ?? "cargo", serverBinary ? serverArgs : ["run", "-p", "volt", "--", ...serverArgs], {
  cwd: workspaceRoot,
  env,
  stdio: "inherit",
  windowsHide: true,
});

child.on("error", (error) => {
  console.error("Could not start the Volt test server:", error.message);
  process.exit(1);
});

const forwardSignal = (signal) => {
  if (!child.killed) {
    child.kill(signal);
  }
};

process.on("SIGINT", () => forwardSignal("SIGINT"));
process.on("SIGTERM", () => forwardSignal("SIGTERM"));

child.on("exit", (code, signal) => {
  if (signal) {
    process.kill(process.pid, signal);
    return;
  }
  process.exit(code ?? 0);
});
