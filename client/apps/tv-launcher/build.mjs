// Packages the TV apps: node build.mjs <webos|tizen|vidaa> --output <new folder>
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { zipSync } from "fflate";

const here = dirname(fileURLToPath(import.meta.url)), repository = resolve(here, "../../..");

export function appVersion() {
  const version = /\[workspace\.package\][^[]*?\bversion\s*=\s*"(\d+\.\d+\.\d+)/.exec(readFileSync(join(repository, "Cargo.toml"), "utf8"))?.[1];
  if (!version) throw new Error("Cargo.toml has no workspace version.");
  return version;
}

function stage(platform, folder) {
  cpSync(join(here, "app"), folder, { recursive: true });
  cpSync(join(repository, "resources/brand/volt-mark.svg"), join(folder, "volt-mark.svg"));
  cpSync(join(repository, "client/packages/web-ui/src/fonts"), join(folder, "fonts"), { recursive: true });
  for (const licence of readdirSync(repository).filter(name => name.startsWith("LICENSE"))) cpSync(join(repository, licence), join(folder, licence));
  const page = join(folder, "index.html"), html = readFileSync(page, "utf8").replace('data-platform=""', `data-platform="${platform}"`);
  // Samsung's own calls come from a script that is already on the TV.
  writeFileSync(page, platform === "tizen" ? html.replace("  <script", '  <script src="$WEBAPIS/webapis/webapis.js"></script>\n  <script') : html);
}

function configure(source, folder, file) {
  cpSync(join(source, "assets"), folder, { recursive: true });
  const text = readFileSync(join(source, file), "utf8");
  if (!text.includes('"0.0.0"')) throw new Error(`${file} must leave its version as 0.0.0.`);
  writeFileSync(join(folder, file), text.replace('"0.0.0"', `"${appVersion()}"`));
}

function webos(output, folder) {
  configure(join(here, "../webos"), folder, "appinfo.json");
  const tool = join(here, "node_modules/@webos-tools/cli/bin/ares-package.js");
  const run = spawnSync(process.execPath, [tool, "--no-minify", folder, "--outdir", output], { stdio: "inherit" });
  if (run.status !== 0) throw new Error("ares-package failed.");
  return readdirSync(output).find(name => name.endsWith(".ipk"));
}

function tizen(output, folder) {
  configure(join(here, "../tizen"), folder, "config.xml");
  const files = {};
  for (const name of readdirSync(folder, { recursive: true })) {
    const path = join(folder, name);
    if (statSync(path).isFile()) files[relative(folder, path).split(sep).join("/")] = readFileSync(path);
  }
  const name = `VOLT-Samsung-${appVersion()}-unsigned.wgt`;
  writeFileSync(join(output, name), zipSync(files));
  return name;
}

/** VIDAA apps are websites: the folder itself is what gets hosted. */
const vidaa = () => "app";

export function packageApp(platform, output) {
  const make = { webos, tizen, vidaa }[platform];
  if (!make) throw new Error("Choose webos, tizen or vidaa.");
  if (existsSync(output)) throw new Error("Choose a new output folder. Existing files are not overwritten.");
  mkdirSync(output, { recursive: true });
  const folder = join(output, "app");
  stage(platform, folder);
  return join(output, make(output, folder));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [platform, flag, output, ...rest] = process.argv.slice(2);
  if (flag !== "--output" || !output || rest.length) throw new Error("Usage: node client/apps/tv-launcher/build.mjs <webos|tizen|vidaa> --output <new folder>");
  console.log(`Built ${packageApp(platform, resolve(output))}`);
}
