import { resolve } from "node:path";

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  base: "/player/",
  plugins: [react()],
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
