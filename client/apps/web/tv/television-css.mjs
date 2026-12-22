// Rewrites the player's stylesheets for the browsers built into older TVs.
//
// A Samsung or LG television keeps the browser it was sold with, so a 2020 set
// still runs Chromium 68. The modern stylesheets stay the only source: this
// PostCSS plugin adds what those browsers need, and tv/layout-support.ts does the
// parts that CSS alone cannot (flex gap, aspect-ratio and :has).
import { createHash } from "node:crypto";
import isPseudoClass from "@csstools/postcss-is-pseudo-class";
import postcss from "postcss";
import selectorParser from "postcss-selector-parser";
import valueParser from "postcss-value-parser";

const VIEWPORT = { vw: 19.2, vh: 10.8, vmin: 10.8, vmax: 19.2 };
const NO_MATH = "not (width: min(1px, 2px))";
const MATH = /\b(?:min|max|clamp)\(/;
const round = value => Number(value.toFixed(3));

/** Splits function arguments at top-level commas. */
function splitArguments(nodes) {
  const parts = [[]];
  for (const node of nodes) {
    if (node.type === "div" && node.value === ",") parts.push([]);
    else parts.at(-1).push(node);
  }
  return parts;
}
const text = nodes => valueParser.stringify(nodes).trim();

/** The value in CSS pixels on a full-HD television, or null when it depends on layout. */
export function pixels(nodes) {
  const tokens = nodes.filter(node => node.type !== "space" && node.type !== "comment");
  let position = 0;
  const factor = () => {
    const node = tokens[position++];
    if (!node) return null;
    if (node.type === "function") {
      if (node.value === "" || node.value === "calc") return pixels(node.nodes);
      if (!["min", "max", "clamp"].includes(node.value)) return null;
      const values = splitArguments(node.nodes).map(pixels);
      if (values.includes(null)) return null;
      return node.value === "clamp" ? Math.max(values[0], Math.min(values[1], values[2])) : Math[node.value](...values);
    }
    const number = node.type === "word" && valueParser.unit(node.value);
    if (!number) return null;
    const scale = { "": 1, px: 1, rem: 16, ...VIEWPORT }[number.unit];
    return scale === undefined ? null : Number(number.number) * scale;
  };
  const term = () => {
    let left = factor();
    while (["*", "/"].includes(tokens[position]?.value)) {
      const operator = tokens[position++].value, right = factor();
      if (left === null || right === null) left = null;
      else left = operator === "*" ? left * right : left / right;
    }
    return left;
  };
  let total = term();
  while (["+", "-"].includes(tokens[position]?.value)) {
    const operator = tokens[position++].value, right = term();
    if (total === null || right === null) total = null;
    else total = operator === "+" ? total + right : total - right;
  }
  return position === tokens.length ? total : null;
}

/** Replaces min(), max() and clamp() with what they come to on a television. */
export function withoutMath(value) {
  const parsed = valueParser(value);
  parsed.walk(node => {
    if (node.type !== "function" || !["min", "max", "clamp"].includes(node.value)) return;
    const parts = splitArguments(node.nodes);
    const exact = pixels([node]);
    let replacement;
    if (exact !== null) {
      const preferred = node.value === "clamp" ? parts[1] : null;
      replacement = preferred && Math.abs(pixels(preferred) - exact) < 0.01 ? text(preferred)
        : preferred && /vw|vh/.test(text(preferred)) ? `${round(exact / VIEWPORT.vw)}vw` : `${round(exact)}px`;
    } else {
      const known = parts.filter(part => pixels(part) !== null), unknown = parts.filter(part => pixels(part) === null);
      // A floor only matters on small screens; a ceiling in pixels matters on a TV.
      const chosen = node.value === "clamp" ? parts[1] : node.value === "min" && known.length ? known[0] :
        unknown.find(part => text(part).includes("var(")) ?? unknown[0];
      replacement = withoutMath(text(chosen));
      if (/ [-+*/] /.test(replacement) && !/^calc\(/.test(replacement)) replacement = `calc(${replacement})`;
    }
    Object.assign(node, { type: "word", value: replacement, nodes: undefined });
    return false;
  });
  return parsed.toString();
}

/** `width: min(620px, 68%)` is exactly a width with a maximum. */
function widthWithMaximum(value) {
  const parsed = valueParser(value).nodes;
  if (parsed.length !== 1 || parsed[0].type !== "function" || parsed[0].value !== "min") return null;
  const parts = splitArguments(parsed[0].nodes);
  if (parts.length !== 2) return null;
  const percent = parts.find(part => /^[\d.]+%$/.test(text(part))), other = parts.find(part => part !== percent);
  return percent && other ? { width: withoutMath(text(other)), maximum: text(percent) } : null;
}

/** Writes `inset` and the inline and block shorthands as the sides they mean in a left-to-right page. */
export function physicalSides(prop, value) {
  const values = () => valueParser(value).nodes.filter(node => node.type !== "space").map(node => valueParser.stringify(node));
  if (prop === "inset") {
    const [top, right = top, bottom = top, left = right] = values();
    return [["top", top], ["right", right], ["bottom", bottom], ["left", left]];
  }
  const [, name, axis, edge] = /^(margin|padding|inset|border)-(inline|block)(?:-(start|end))?$/.exec(prop) ?? [];
  if (!name) return null;
  const sides = axis === "inline" ? ["left", "right"] : ["top", "bottom"];
  const property = side => name === "inset" ? side : `${name}-${side}`;
  if (edge) return [[property(sides[edge === "start" ? 0 : 1]), value]];
  if (name === "border") return sides.map(side => [property(side), value]);
  const [start, end = start] = values();
  return [[property(sides[0]), start], [property(sides[1]), end]];
}

const ownPart = part => ["class", "id", "tag", "attribute"].includes(part.type);
/** The compound selector around a node, without its states and pseudo-elements. */
function subjectOf(node) {
  let holder = node;
  while (holder.parent?.parent?.type === "pseudo") holder = holder.parent.parent;
  const siblings = holder.parent.nodes, at = siblings.indexOf(holder);
  let start = at, end = at;
  while (start > 0 && siblings[start - 1].type !== "combinator") start--;
  while (end < siblings.length - 1 && siblings[end + 1].type !== "combinator") end++;
  return siblings.slice(start, end + 1).filter(ownPart).map(String).join("").trim();
}
const hasAttribute = (subject, inner) =>
  `data-tv-has-${createHash("sha256").update(`${subject}|${inner}`).digest("hex").slice(0, 8)}`;

/**
 * `.a :is(.b .c)` could also match an .a inside a .b, so the plugin leaves it.
 * These stylesheets only ever mean `.a .b .c`.
 */
function inlineNestedLists(selectors) {
  selectors.walkPseudos(pseudo => {
    if (pseudo.value !== ":is") return;
    const before = pseudo.prev(), after = pseudo.next();
    if (pseudo.nodes.length !== 1 || before && before.type !== "combinator" || after && after.type !== "combinator" && after.type !== "pseudo") {
      throw new Error(`Older TVs cannot use ${pseudo.parent}. Write the selectors out in full.`);
    }
    const spaces = pseudo.spaces.before;
    pseudo.replaceWith(...pseudo.nodes[0].nodes.map((node, index) => node.clone(index ? {} : { spaces: { before: spaces, after: "" } })));
  });
}

/** Elements a rule applies to at any time, for finding them from script. */
function elementSelectors(rule) {
  const found = [];
  selectorParser(root => root.each(selector => {
    if (selector.some(node => node.type === "pseudo" && /^::|^:(before|after)$/.test(node.value))) return;
    // The last compound is enough: the browser's own cascade decides the value.
    const last = selector.nodes.filter(node => node.type !== "comment");
    let start = last.length;
    while (start > 0 && last[start - 1].type !== "combinator") start--;
    const own = last.slice(start).filter(ownPart).map(String).join("").trim();
    if (own) found.push(own);
    // `.row > *` and similar still name their parent's children.
    else if (start > 0) found.push("*");
  })).processSync(rule.selector);
  return found;
}

/** @param collected receives what tv/layout-support.ts has to handle at run time. */
export function televisionCss(collected = { gap: new Set(), ratio: new Set(), has: new Map() }) {
  return [{
    postcssPlugin: "volt-television-css",
    Once(root) {
      root.walkRules(rule => {
        if (rule.parent?.type === "atrule" && /keyframes$/.test(rule.parent.name)) return;
        if (!/:(?:not|has|focus-visible)/.test(rule.selector)) return;
        rule.selector = selectorParser(selectors => {
          selectors.walkPseudos(pseudo => {
            // A remote has no pointer to tell apart, so every focused control shows its ring.
            if (pseudo.value === ":focus-visible") pseudo.value = ":focus";
          });
          selectors.walkPseudos(pseudo => {
            if (pseudo.value !== ":has") return;
            const subject = subjectOf(pseudo), inner = pseudo.nodes.map(node => String(node).trim()).join(", ");
            if (!subject) throw rule.error("Name the element before :has() so that older TVs can find it.");
            const attribute = hasAttribute(subject, inner);
            collected.has.set(attribute, { attribute, subject, inner: pseudo.nodes.map(node => String(node).trim()) });
            pseudo.replaceWith(selectorParser.attribute({ attribute }));
          });
          selectors.walkPseudos(pseudo => {
            if (pseudo.value !== ":not" || pseudo.nodes.length < 2) return;
            pseudo.replaceWith(...pseudo.nodes.map(node => selectorParser.pseudo({
              value: ":not", nodes: [selectorParser.selector({ nodes: node.nodes.map(child => child.clone({ spaces: { before: "", after: "" } })) })],
            })));
          });
        }).processSync(rule.selector);
      });
    },
    // Runs once the plugin below has expanded every :is().
    OnceExit(root) {
      root.walkRules(rule => {
        if (rule.selector.includes(":is(")) rule.selector = selectorParser(inlineNestedLists).processSync(rule.selector);
        if (rule.parent?.type === "atrule" && /keyframes$/.test(rule.parent.name)) return;
        // A browser accepts any value that contains var() and only later finds that it
        // cannot use it, by which time an earlier declaration is no longer there to
        // fall back on. Those go in a block that newer browsers skip.
        const later = [];
        // A separate pass, because PostCSS does not visit what replaces a declaration.
        for (const declaration of rule.nodes.filter(node => node.type === "decl")) {
          const { prop, value, important } = declaration, sides = physicalSides(prop, value);
          if (sides) declaration.replaceWith(sides.map(([prop, value]) => postcss.decl({ prop, value, important })));
        }
        rule.each(declaration => {
          if (declaration.type !== "decl") return;
          declaration.value = declaration.value.replace(/env\(\s*safe-area-inset-\w+\s*(?:,[^)]*)?\)/g, "0px")
            .replace(/(\d)(?:s|d|l)v([hw])\b/g, "$1v$2");
          const { prop, value } = declaration;
          if (/^(?:row-|column-|grid-)?gap$/.test(prop)) for (const selector of elementSelectors(rule)) collected.gap.add(selector);
          if (prop === "aspect-ratio") {
            const [width, height = 1] = value.split("/").map(Number);
            const ratio = Number.isFinite(width) ? round(width / Number(height)) : "none";
            for (const selector of elementSelectors(rule)) collected.ratio.add(selector);
            declaration.cloneBefore({ prop: "--tv-ratio", value: String(ratio) });
            let percent = null;
            rule.walkDecls("width", width => { percent = /^([\d.]+)%$/.exec(width.value)?.[1] ?? percent; });
            if (/::?(before|after)/.test(rule.selector) && percent && ratio !== "none") {
              rule.after(postcss.atRule({ name: "supports", params: "not (aspect-ratio: 1)", nodes: [
                postcss.rule({ selector: rule.selector, nodes: [
                  postcss.decl({ prop: "height", value: "0" }), postcss.decl({ prop: "padding-top", value: `${round(percent / ratio)}%` }),
                ] }),
              ] }));
            }
          }
          if (value.includes("color-mix(")) {
            const mixed = valueParser(value);
            mixed.walk(node => {
              if (node.type !== "function" || node.value !== "color-mix") return;
              const first = text(splitArguments(node.nodes)[1]).replace(/\s*[\d.]+%$/, "");
              Object.assign(node, { type: "word", value: first, nodes: undefined });
            });
            // The mixes only tint a control under a pointer; the plain colour does as well on a TV.
            if (/transparent/.test(value)) declaration.remove();
            else declaration.value = mixed.toString();
            return;
          }
          // What follows a declaration in that block has to stay after it, as `padding-left` after `padding`.
          if (!MATH.test(value)) { if (later.length && declaration.parent) later.push(declaration.clone()); return; }
          const { important } = declaration, bounded = prop === "width" ? widthWithMaximum(value) : null;
          if (bounded) {
            later.push(postcss.decl({ prop, value: bounded.width, important }), postcss.decl({ prop: "max-width", value: bounded.maximum, important }));
          } else if (prop.startsWith("--") || value.includes("var(")) {
            later.push(postcss.decl({ prop, value: withoutMath(value), important }));
          } else {
            declaration.cloneBefore({ value: withoutMath(value) });
            if (later.length) later.push(declaration.clone({ value: withoutMath(value) }));
          }
        });
        if (later.length) {
          rule.after(postcss.atRule({ name: "supports", params: NO_MATH, nodes: [postcss.rule({ selector: rule.selector, nodes: later })] }));
        }
      });
    },
  }, isPseudoClass({ preserve: false })];
}

/** What the run-time half needs, gathered from every stylesheet before bundling starts. */
export async function collectLayoutRules(stylesheets) {
  const collected = { gap: new Set(), ratio: new Set(), has: new Map() };
  for (const { css, from } of stylesheets) await postcss(televisionCss(collected)).process(css, { from });
  return { gap: [...collected.gap].sort(), ratio: [...collected.ratio].sort(), has: [...collected.has.values()] };
}
