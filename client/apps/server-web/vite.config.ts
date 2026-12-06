import { resolve } from "node:path";

import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";

function normalizeBasePath(value: string): string {
  const trimmed = value.trim();
  if (!trimmed || trimmed === "/") {
    return "/";
  }
  const withLeadingSlash = trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
  return withLeadingSlash.endsWith("/") ? withLeadingSlash : `${withLeadingSlash}/`;
}

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), "");
  const adminBase = normalizeBasePath(env.VOLT_SERVER_WEB_BASE ?? "/admin/");
  const appReactPath = resolve(__dirname, "node_modules/react");
  const appReactDomPath = resolve(__dirname, "node_modules/react-dom");

  return {
    base: adminBase,
    plugins: [react()],
    resolve: {
      alias: {
        react: appReactPath,
        "react-dom": appReactDomPath,
        "react/jsx-runtime": resolve(appReactPath, "jsx-runtime.js"),
        "react/jsx-dev-runtime": resolve(appReactPath, "jsx-dev-runtime.js"),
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
      port: 4174,
    },
    test: {
      include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
      environment: "jsdom",
      setupFiles: "./src/test/setup.ts",
    },
  };
});
