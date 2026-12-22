import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./app";
import "./styles.css";

import { initializeLanguage } from "@volt/web-foundation";
import { initializeAppearance } from "@volt/web-ui";
import "../../../packages/web-ui/src/glass.css";
import "../../../packages/web-ui/src/typography.css";
import "../../../packages/web-ui/src/product.css";

import "./admin-workspace.css";
import "./server-pages.css";
import "../../../packages/web-ui/src/controls.css";

initializeAppearance();

const root = document.getElementById("root");

if (!root) {
  throw new Error("Volt web root element was not found");
}

void initializeLanguage().then(() => createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
));

