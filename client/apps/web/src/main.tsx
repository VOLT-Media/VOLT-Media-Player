import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./app";
import { watchForClientUpdates } from "./client-update";
import { initializeTelevisionApp } from "./television-app";
import { installNativeHost } from "./native-host";
import "./styles.css";
import "./mobile.css";
import "./desktop-tv.css";

import { initializeLanguage } from "@volt/web-foundation";
import { initializeAppearance } from "@volt/web-ui";
import "../../../packages/web-ui/src/glass.css";
import "../../../packages/web-ui/src/typography.css";
import "../../../packages/web-ui/src/product.css";
import "./home-layout.css";
import "./secondary-pages.css";
import "./tv-browse.css";
import "../../../packages/web-ui/src/controls.css";

initializeAppearance();
initializeTelevisionApp();
installNativeHost();
watchForClientUpdates();

const root = document.getElementById("root");

if (!root) {
  throw new Error("Volt web root element was not found");
}

void initializeLanguage().then(() => createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
));

