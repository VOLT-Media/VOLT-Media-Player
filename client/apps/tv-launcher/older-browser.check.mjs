// Opens the packaged LG app in the browser of a 2020 LG TV, using only remote keys,
// against a real new server: find the server, sign in, browse, exit.
//
//   VOLT_E2E_SERVER_BINARY  the built server; needs "cargo xtask web build" too
//   VOLT_TV_BROWSER         Chromium 68, such as snapshot 561732
//
// Playwright cannot drive a browser this old, so this speaks its debugging protocol.
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { packageApp } from "./build.mjs";

const repository = resolve(fileURLToPath(import.meta.url), "../../../..");
const { VOLT_E2E_SERVER_BINARY: server, VOLT_TV_BROWSER: browser } = process.env;
if (!server || !browser) throw new Error("Set VOLT_E2E_SERVER_BINARY and VOLT_TV_BROWSER.");

const AGENT = "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/68.0.3440.106 Safari/537.36 WebAppManager";
const KEYS = { ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, Enter: 13, GoBack: 461 };
const owner = { username: "tv-owner", password: "tv-check-password" };
const port = 19280, folder = mkdtempSync(join(tmpdir(), "volt-tv-check-")), evidence = join(repository, ".tmp/older-tv");
const pause = milliseconds => new Promise(done => setTimeout(done, milliseconds));
const children = [];

async function until(what, attempt, milliseconds = 30_000) {
  for (const end = Date.now() + milliseconds; ;) {
    const value = await Promise.resolve().then(attempt).catch(() => null);
    if (value) return value;
    if (Date.now() > end) throw new Error(`Timed out: ${what}`);
    await pause(100);
  }
}

async function startServer() {
  const data = join(folder, "server");
  mkdirSync(data);
  children.push(spawn(server, ["serve", "--listen", `127.0.0.1:${port}`], { cwd: repository, stdio: "ignore", env: {
    ...process.env, VOLT_SMG_BASE_URL: "", VOLT_DATABASE_PATH: join(data, "volt.sqlite3"), VOLT_SEARCH_ENABLED: "false", VOLT_SEARCH_DATA_DIR: join(data, "search"),
    VOLT_SUBTITLE_ARTIFACTS_DIR: join(data, "subtitles"), VOLT_PLAYBACK_HLS_ROOT_DIR: join(data, "hls"), VOLT_WEB_ASSET_DIR: join(repository, "resources/web"),
  } }));
  await until("the server starts", async () => (await fetch(`http://127.0.0.1:${port}/health`)).ok);
  const device = { clientDeviceId: "tv-check-setup", name: "Setup", platform: "web" };
  const ask = async (query, input, headers = {}) => {
    const response = await fetch(`http://127.0.0.1:${port}/graphql`, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify({ query, variables: { input } }) });
    const { data, errors } = await response.json();
    if (errors) throw new Error(JSON.stringify(errors));
    return data;
  };
  const { requestClientAuthorization: client } = await ask("mutation($input: ClientAuthorizationInput!) { requestClientAuthorization(input: $input) { clientToken } }", device);
  await ask("mutation($input: BootstrapOwnerInput!) { bootstrapOwnerBrowser(input: $input) { viewer { id } } }", { ...owner, displayName: "TV owner", device }, { "x-volt-client": client.clientToken });
}

async function startTelevision() {
  const debugging = port + 1;
  children.push(spawn(browser, ["--headless", "--no-sandbox", "--disable-gpu", "--no-proxy-server", `--remote-debugging-port=${debugging}`, `--user-data-dir=${join(folder, "browser")}`,
    // A name on the home network, because a page on 127.0.0.1 has rights that one on a LAN address lacks.
    "--host-resolver-rules=MAP volt.local 127.0.0.1", "--window-size=1920,1080", `--user-agent=${AGENT}`, "about:blank"], { stdio: "ignore" }));
  const page = await until("the browser starts", async () => (await (await fetch(`http://127.0.0.1:${debugging}/json`)).json()).find(target => target.type === "page"));
  const socket = new WebSocket(page.webSocketDebuggerUrl), waiting = new Map(), problems = [];
  let last = 0;
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.method === "Runtime.exceptionThrown") problems.push(message.params.exceptionDetails.exception?.description ?? message.params.exceptionDetails.text);
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  });
  await new Promise(done => socket.addEventListener("open", done));
  const send = async (method, params = {}) => {
    const { error, result } = await new Promise(done => { waiting.set(++last, done); socket.send(JSON.stringify({ id: last, method, params })); });
    if (error) throw new Error(`${method}: ${error.message}`);
    return result;
  };
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1920, height: 1080, deviceScaleFactor: 1, mobile: false });
  await send("Page.addScriptToEvaluateOnNewDocument", { source: "window.close = () => { document.title = 'closed'; };" });
  const read = async expression => (await send("Runtime.evaluate", { expression, returnByValue: true })).result.value;
  return {
    problems, read,
    open: url => send("Page.navigate", { url }),
    see: (text, milliseconds) => until(`"${text}" on screen`, () => read(`document.body.innerText.toLowerCase().includes(${JSON.stringify(text.toLowerCase())})`), milliseconds),
    async press(...keys) {
      for (const key of keys) {
        const code = { key, code: key, windowsVirtualKeyCode: KEYS[key], nativeVirtualKeyCode: KEYS[key] };
        await send("Input.dispatchKeyEvent", { type: key === "Enter" ? "keyDown" : "rawKeyDown", ...code, ...(key === "Enter" ? { text: "\r" } : {}) });
        await send("Input.dispatchKeyEvent", { type: "keyUp", ...code });
        await pause(150);
      }
    },
    async type(text) { for (const character of text) await send("Input.dispatchKeyEvent", { type: "char", text: character }); },
    async picture(name) {
      mkdirSync(evidence, { recursive: true });
      writeFileSync(join(evidence, `${name}.png`), Buffer.from((await send("Page.captureScreenshot")).data, "base64"));
    },
  };
}

let television;
try {
  packageApp("webos", join(folder, "package"));
  [television] = await Promise.all([startTelevision(), startServer()]);
  const { open, picture, press, read, see, type } = television;
  /** Moves with the arrow until the control with this text or type has the focus. */
  const reach = async (arrow, matches) => {
    for (let step = 0; step < 12; step++) {
      if (await read(`(element => Boolean(${matches}))(document.activeElement)`)) return;
      await press(arrow);
    }
    throw new Error(`The ${arrow} key never reached ${matches}`);
  };

  await open(pathToFileURL(join(folder, "package/app/index.html")).href);
  await see("Choose your server");
  await reach("ArrowRight", "element.id === 'type'");
  await press("Enter");
  await type(`volt.local:${port}`);
  await press("Enter");
  await see("Use username and password", 60_000);
  await picture("sign-in");
  await reach("ArrowDown", "/username and password/i.test(element.textContent)");
  await press("Enter");
  await until("the sign-in form", () => read("document.activeElement.tagName === 'INPUT'"));
  await type(owner.username);
  await reach("ArrowDown", "element.type === 'password'");
  await type(owner.password);
  await press("Enter");
  await until("Home opens", () => read("location.pathname.replace(/[/]$/, '') === '/player' && Boolean(document.querySelector('.browse-shell'))"));
  await pause(1000);
  await picture("home");
  // One press can go to the menu first.
  await until("Back asks before leaving", async () => { await press("GoBack"); return read("Boolean(document.querySelector('[aria-label=\"Exit VOLT\"]'))"); }, 5000);
  await picture("exit");
  await press("Enter");
  await until("the app closes", () => read("document.title === 'closed'"), 5000);
  if (television.problems.length) throw new Error(`The page reported errors:\n${television.problems.join("\n")}`);
  console.log("The LG app found the server, signed in, browsed and closed in Chromium 68.");
} catch (error) {
  await television?.picture("failure").catch(() => {});
  console.error(error, television?.problems ?? "");
  process.exitCode = 1;
} finally {
  for (const child of children) child.kill("SIGKILL");
  await pause(300);
  rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
}
process.exit();
