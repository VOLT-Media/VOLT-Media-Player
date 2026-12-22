import { globSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

import { mergeConfig } from "vite";

import base from "./vite.config";
import { collectLayoutRules, televisionCss } from "./tv/television-css.mjs";

const layoutModule = "virtual:volt-television-layout";

/** The same player for the browsers in 2020 to 2023 TVs. Run through tv/build.mjs. */
export default mergeConfig({
  ...base,
  // Televisions play audiobooks but show no book pages, so they need no PDF reader.
  plugins: base.plugins?.filter(plugin => !(plugin && "name" in plugin && plugin.name === "volt-pdf-support")),
}, {
  plugins: [{
    name: "volt-no-pdf-reader",
    enforce: "pre",
    resolveId: (id: string) => id === "./pdf-pages" ? "\0volt-no-pdf-reader" : undefined,
    load: (id: string) => id === "\0volt-no-pdf-reader" ? "export default () => null;" : undefined,
  }, {
    name: "volt-older-television",
    enforce: "pre",
    resolveId: (id: string) => id === layoutModule ? `\0${layoutModule}` : undefined,
    async load(id: string) {
      if (id !== `\0${layoutModule}`) return;
      const files = [resolve(__dirname, "src"), resolve(__dirname, "../../packages/web-ui/src")]
        .flatMap(folder => globSync("**/*.css", { cwd: folder }).map(file => resolve(folder, file)));
      const rules = await collectLayoutRules(files.map(from => ({ css: readFileSync(from, "utf8"), from })));
      return `export default ${JSON.stringify(rules)};`;
    },
    transform: (code: string) => code.includes("../../pkg/volt_client_wasm") ? code.replaceAll("../../pkg/volt_client_wasm", "../../pkg-tv/volt_client_wasm") : undefined,
  }],
  css: { postcss: { plugins: televisionCss() } },
  build: {
    target: "chrome68",
    cssTarget: "chrome68",
    outDir: "dist-tv",
    assetsDir: "tv-assets",
    manifest: "manifest.json",
    rollupOptions: { input: resolve(__dirname, "tv/older-television.ts") },
  },
});
