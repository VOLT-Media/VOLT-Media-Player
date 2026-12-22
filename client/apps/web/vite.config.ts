import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

/** Character maps, fonts and picture decoders that the PDF reader fetches when a file needs them. */
function pdfSupport(): Plugin {
  const source = resolve(__dirname, "node_modules/pdfjs-dist");
  const wanted = (folder: string) => readdirSync(join(source, folder))
    // The reader runs no scripts from PDF files.
    .filter(name => !/quickjs/i.test(name)).map(name => `${folder}/${name}`);
  const files = () => ["cmaps", "standard_fonts", "wasm"].flatMap(wanted);
  return {
    name: "volt-pdf-support",
    generateBundle() {
      for (const file of files()) this.emitFile({ type: "asset", fileName: `pdfjs/${file}`, source: readFileSync(join(source, file)) });
    },
    configureServer(server) {
      server.middlewares.use("/player/pdfjs", (request, response, next) => {
        const file = files().find(name => `/${name}` === request.url);
        if (file) response.end(readFileSync(join(source, file))); else next();
      });
    },
  };
}

export default defineConfig({
  base: "/player/",
  plugins: [react(), pdfSupport()],
  resolve: {
    dedupe: ["react", "react-dom"],
    alias: {
      react: resolve(__dirname, "node_modules/react"),
      "react-dom": resolve(__dirname, "node_modules/react-dom"),
      "@volt/web-foundation": resolve(
        __dirname,
        "../../packages/web-foundation/src/index.ts",
      ),
      "@volt/web-ui": resolve(__dirname, "../../packages/web-ui/src/index.ts"),
      "@volt/web-ui/styles.css": resolve(
        __dirname,
        "../../packages/web-ui/src/styles.css",
      ),
    },
  },
  server: {
    port: 4173,
  },
  test: {
    exclude: ["e2e/**"],
    include: ["src/**/*.test.ts", "src/**/*.test.tsx", "tv/**/*.test.{ts,mjs}", "scripts/**/*.test.mjs"],
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
  },
});
