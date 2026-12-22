/**
 * Layout that browsers in older TVs cannot do from CSS: flex gap (before
 * Chromium 84), aspect-ratio (before 88) and :has() (before 105), which the build always turns into an attribute.
 *
 * television-css.mjs lists the selectors that need each one while building, so
 * only those elements are ever measured. Newer browsers skip every part.
 */
export type HasRule = { attribute: string; subject: string; inner: string[] };
export type LayoutRules = { gap: string[]; ratio: string[]; has: HasRule[] };

type Side = "marginTop" | "marginRight" | "marginBottom" | "marginLeft";
type Margins = Partial<Record<Side, string>>;

const px = (value: string) => Number.parseFloat(value) || 0;

function flexGapWorks(): boolean {
  const flex = document.createElement("div");
  flex.style.cssText = "display:flex;flex-direction:column;row-gap:1px;position:absolute;visibility:hidden";
  flex.append(document.createElement("div"), document.createElement("div"));
  document.body.append(flex);
  const works = flex.scrollHeight === 1;
  flex.remove();
  return works;
}

/** Does `inner`, written as inside :has(), match something relative to the element? */
export function hasMatch(element: Element, inner: string): boolean {
  if (inner.startsWith("+")) return element.nextElementSibling?.matches(inner.slice(1).trim()) ?? false;
  return element.querySelector(`:scope ${inner}`) !== null;
}

const margins = new WeakMap<Element, Margins>();
/** Adds space on one side of an item, on top of any margin the stylesheet gives it. */
function space(item: HTMLElement, side: Side, amount: number) {
  const authored = item.computedStyleMap?.().get(side.replace(/[A-Z]/g, letter => `-${letter.toLowerCase()}`))?.toString();
  // An automatic margin already takes all the free space on that side.
  if (authored === "auto") return;
  const own = margins.get(item) ?? {};
  own[side] ??= item.style[side];
  margins.set(item, own);
  item.style[side] = `${px(getComputedStyle(item)[side]) + amount}px`;
}
function restore(item: HTMLElement) {
  const own = margins.get(item);
  if (!own) return;
  for (const side of Object.keys(own) as Side[]) item.style[side] = own[side] ?? "";
  margins.delete(item);
}

const styled = (child: Element): child is HTMLElement => "style" in child;

/** Spaces the items of each flex container. Containers inside others are passed after them. */
export function applyFlexGaps(containers: Iterable<HTMLElement>) {
  const all = Array.from(containers);
  for (const container of all) {
    restore(container);
    Array.from(container.children).filter(styled).forEach(restore);
  }
  all.forEach(applyFlexGap);
}

function applyFlexGap(container: HTMLElement) {
  const style = getComputedStyle(container);
  if (!/flex$/.test(style.display)) return;
  const column = style.flexDirection.startsWith("column"), reverse = style.flexDirection.endsWith("reverse");
  const main = px(column ? style.rowGap : style.columnGap), cross = px(column ? style.columnGap : style.rowGap);
  if (!main && !cross) return;
  const items = Array.from(container.childNodes).filter(node => {
    if (node.nodeType === Node.TEXT_NODE) return !!node.textContent?.trim();
    if (!(node instanceof Element) || !("style" in node)) return false;
    const child = getComputedStyle(node);
    return child.display !== "none" && !/absolute|fixed/.test(child.position);
  });
  const [before, after]: [Side, Side] = column ? ["marginTop", "marginBottom"] : ["marginLeft", "marginRight"];
  items.forEach((item, index) => {
    const next = items[index + 1];
    if (next && main) {
      // Loose text cannot carry a margin, so the element beside it does.
      if (item instanceof HTMLElement || item instanceof SVGElement) space(item as HTMLElement, reverse ? before : after, main);
      else if (next instanceof HTMLElement || next instanceof SVGElement) space(next as HTMLElement, reverse ? after : before, main);
    }
    if (cross && style.flexWrap !== "nowrap" && item instanceof HTMLElement) space(item, column ? "marginRight" : "marginBottom", cross);
  });
  if (cross && style.flexWrap !== "nowrap" && items.length) space(container, column ? "marginRight" : "marginBottom", -cross);
}

const ratioHeights = new WeakSet<Element>();
export function applyAspectRatio(element: HTMLElement) {
  if (ratioHeights.has(element)) { element.style.height = ""; ratioHeights.delete(element); }
  const ratio = Number(getComputedStyle(element).getPropertyValue("--tv-ratio"));
  if (!ratio || !element.offsetWidth) return;
  const height = element.computedStyleMap?.().get("height")?.toString();
  if (height !== undefined && height !== "auto") return;
  element.style.height = `${element.offsetWidth / ratio}px`;
  ratioHeights.add(element);
}

/** Every match in or at the given elements, outer elements before the ones inside them. */
function matching(roots: Iterable<Element>, selector: string): Set<HTMLElement> {
  const found = new Set<HTMLElement>();
  const connected = Array.from(roots).filter(root => root.isConnected);
  for (const root of connected) {
    if (connected.some(other => other !== root && other.contains(root))) continue;
    if (root.matches(selector)) found.add(root as HTMLElement);
    for (const item of root.querySelectorAll<HTMLElement>(selector)) found.add(item);
  }
  return found;
}

/** Keeps the page laid out as the stylesheets intend for as long as it is open. */
export function installLayoutSupport(rules: LayoutRules): () => void {
  const gap = rules.gap.length && !flexGapWorks() ? rules.gap.join() : null;
  const ratio = rules.ratio.length && !CSS.supports("aspect-ratio", "1") ? rules.ratio.join() : null;

  const widths = new Map<Element, number>();
  const sizes = ratio ? new ResizeObserver(entries => {
    for (const { target, contentRect } of entries) {
      if (!target.isConnected) { sizes?.unobserve(target); widths.delete(target); continue; }
      if (widths.get(target) === contentRect.width) continue;
      widths.set(target, contentRect.width);
      applyAspectRatio(target as HTMLElement);
    }
  }) : null;

  function updateConditions() {
    for (const { attribute, subject, inner } of rules.has) {
      for (const element of document.querySelectorAll(subject)) {
        const matches = inner.some(selector => hasMatch(element, selector));
        if (matches !== element.hasAttribute(attribute)) element.toggleAttribute?.(attribute, matches);
      }
    }
  }

  let changed = new Set<Element>();
  let frame = 0;
  function update() {
    frame = 0;
    const roots = changed;
    changed = new Set();
    updateConditions();
    if (ratio) for (const element of matching(roots, ratio)) { applyAspectRatio(element); sizes?.observe(element); }
    if (gap) {
      const outermost = new Set<Element>();
      for (const root of roots) {
        // A container's own margins come partly from the one around it.
        let from = root;
        while (from.parentElement?.matches(gap)) from = from.parentElement;
        outermost.add(from);
      }
      applyFlexGaps(matching(outermost, gap));
    }
  }
  const schedule = () => { frame ||= requestAnimationFrame(update); };
  const observer = new MutationObserver(records => {
    for (const { type, target } of records) {
      if (!(target instanceof Element)) continue;
      // A changed state can restyle the element, what is inside it and the row it sits in.
      changed.add(type === "attributes" ? target.parentElement ?? target : target);
    }
    schedule();
  });
  observer.observe(document.documentElement, {
    childList: true, subtree: true, attributes: true,
    attributeFilter: ["class", "hidden", "open", "aria-pressed", "aria-expanded", "data-device", "data-browse-item"],
  });
  document.addEventListener("focusin", updateConditions);
  document.addEventListener("focusout", updateConditions);
  changed.add(document.body);
  schedule();
  return () => {
    observer.disconnect();
    sizes?.disconnect();
    cancelAnimationFrame(frame);
    document.removeEventListener("focusin", updateConditions);
    document.removeEventListener("focusout", updateConditions);
  };
}
