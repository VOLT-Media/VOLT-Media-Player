// Adds the TV page to a finished player build: dist/tv.html, which the server
// gives to televisions, and dist/tv-assets, the build for older TV browsers.
import { cpSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, transformWithEsbuild } from "vite";
import { lowerWasm } from "./lower-wasm.mjs";

const here = dirname(fileURLToPath(import.meta.url)), web = resolve(here, ".."), dist = join(web, "dist");
if (!existsSync(join(dist, "index.html"))) throw new Error('Build the player first with "npm run build".');

await lowerWasm({ repository: resolve(web, "../../.."), output: join(web, "pkg-tv") });
await build({ root: web, configFile: join(web, "vite.television.config.ts") });

const manifest = JSON.parse(readFileSync(join(web, "dist-tv/manifest.json"), "utf8"));
const entry = Object.values(manifest).find(chunk => chunk.isEntry);
const styles = [], visited = new Set();
(function collect(chunk) {
  if (visited.has(chunk)) return;
  visited.add(chunk);
  // The page needs all its styles before the player itself has been fetched, and the
  // corrections for older TVs come after the stylesheets that they correct.
  [...chunk.imports ?? [], ...chunk.dynamicImports ?? []].forEach(name => collect(manifest[name]));
  chunk.css?.forEach(file => styles.push(`/player/${file}`));
})(entry);

let page = readFileSync(join(dist, "index.html"), "utf8");
const module = /\s*<script\b[^>]*type="module"[^>]*src="([^"]+)"[^>]*><\/script>/, stylesheet = /\s*<link\b[^>]*rel="stylesheet"[^>]*href="([^"]+)"[^>]*>/g;
const modern = { entry: module.exec(page)?.[1], styles: [...page.matchAll(stylesheet)].map(match => match[1]) };
if (!modern.entry || !modern.styles.length) throw new Error("The player page did not have the expected script and styles.");
const builds = { modern, older: { entry: `/player/${entry.file}`, styles } };
const { code: start } = await transformWithEsbuild(readFileSync(join(here, "start.js"), "utf8"), "start.js", { target: "es5", minify: true });
// A remote scrolls by moving focus, so a TV has no use for scroll bars.
page = page.replace(module, "").replace(stylesheet, "").replace("</head>", "  <style>::-webkit-scrollbar { display: none; }</style>\n  </head>").replace("</body>", () =>
  `  <script type="application/json" id="volt-builds">${JSON.stringify(builds)}</script>\n    <script>${start.trim()}</script>\n  </body>`);

// The TV apps ask for this picture to find out whether an address is a VOLT server.
cpSync(join(here, "volt-server.svg"), join(dist, "volt-server.svg"));
rmSync(join(dist, "tv-assets"), { recursive: true, force: true });
cpSync(join(web, "dist-tv/tv-assets"), join(dist, "tv-assets"), { recursive: true });
writeFileSync(join(dist, "tv.html"), page);
rmSync(join(web, "dist-tv"), { recursive: true });
console.log("Added the TV page and the build for older TV browsers.");
