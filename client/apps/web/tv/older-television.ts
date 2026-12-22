/** The player's entry point for browsers in older TVs. See tv/README.md. */
import "core-js/stable";
import "./older-television.css";
import rules from "virtual:volt-television-layout";
import { installLayoutSupport } from "./layout-support";

// Chromium 68 has Element.prototype.append and friends, but not this.
if (!Element.prototype.toggleAttribute) {
  Element.prototype.toggleAttribute = function (name: string, force?: boolean) {
    const present = this.hasAttribute(name), wanted = force ?? !present;
    if (wanted && !present) this.setAttribute(name, "");
    else if (!wanted && present) this.removeAttribute(name);
    return wanted;
  };
}

installLayoutSupport(rules);
void import("../src/main");
