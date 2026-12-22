/** Lays a page file of an EPUB out in screens, and finds text on them. */

export type Appearance = { size: number; theme: "dark" | "sepia" | "light" };
export type Layout = { width: number; stride: number; pages: number };

const GAP = 48;
const TWO_COLUMNS_FROM = 1000;
const THEMES = { dark: ["#14151a", "#d8dae0"], sepia: ["#f3e9d2", "#43372a"], light: ["#ffffff", "#1c1d21"] } as const;
export const themeColors = (theme: Appearance["theme"]) => THEMES[theme];

function styles({ size, theme }: Appearance, width: number, height: number) {
  const [background, color] = THEMES[theme];
  const column = width >= TWO_COLUMNS_FROM ? (width - GAP) / 2 : width;
  // Books bring colours for white paper. Other papers need all text in the paper's own colour.
  const recolor = theme === "light" ? "" : "body *:not(img):not(svg *) { color: inherit !important; background-color: transparent !important; } a { text-decoration: underline; }";
  return `
    html { height: ${height}px !important; margin: 0 !important; padding: 0 !important; overflow: hidden !important; background: ${background} !important; font-size: ${size}% !important; }
    body { box-sizing: border-box !important; width: auto !important; max-width: none !important; height: ${height}px !important; margin: 0 !important; padding: 0 !important;
      column-width: ${column}px !important; column-gap: ${GAP}px !important; column-fill: auto !important; background: transparent !important; color: ${color} !important;
      line-height: 1.6; overflow-wrap: break-word; }
    img, svg, video { max-width: 100% !important; max-height: ${height - 8}px !important; object-fit: contain; break-inside: avoid; }
    pre { white-space: pre-wrap; } table { max-width: 100%; }
    ${recolor}`;
}

/** Applies the look and returns how many screens there are. */
export function layOut(page: Document, appearance: Appearance, width: number, height: number): Layout {
  const id = "volt-reader-style";
  let style = page.getElementById(id);
  if (!style) {
    style = page.createElementNS("http://www.w3.org/1999/xhtml", "style") as HTMLElement;
    style.id = id;
    (page.head ?? page.documentElement).append(style);
  }
  style.textContent = styles(appearance, width, height);
  const stride = width + GAP;
  // The last column has no gap after it.
  return { width, stride, pages: Math.max(1, Math.round((page.documentElement.scrollWidth + GAP) / stride + 0.49)) };
}

export function showPage(page: Document, layout: Layout, index: number) {
  page.documentElement.scrollLeft = index * layout.stride;
}

function* texts(page: Document): Generator<{ node: Text; start: number }> {
  if (!page.body) return;
  const walker = page.createTreeWalker(page.body, NodeFilter.SHOW_TEXT);
  let start = 0;
  for (let node = walker.nextNode() as Text | null; node; node = walker.nextNode() as Text | null) {
    if (node.data.trim()) yield { node, start };
    start += node.data.length;
  }
}

/** The number of characters before the first one on the screen now. */
export function firstVisible(page: Document): number {
  const range = page.createRange();
  for (const { node, start } of texts(page)) {
    range.selectNodeContents(node);
    if (range.getBoundingClientRect().right <= 0) continue;
    let low = 0, high = node.data.length - 1;
    while (low < high) {
      const middle = (low + high) >> 1;
      range.setStart(node, middle);
      range.setEnd(node, middle + 1);
      const box = range.getBoundingClientRect();
      if (box.right > 0 && box.width > 0) high = middle; else low = middle + 1;
    }
    return start + low;
  }
  return 0;
}

const pageOf = (page: Document, layout: Layout, box: DOMRect) =>
  Math.min(layout.pages - 1, Math.max(0, Math.floor((box.left + page.documentElement.scrollLeft + 1) / layout.stride)));

/** The screen that shows a character. */
export function pageOfText(page: Document, layout: Layout, offset: number): number {
  if (!offset) return 0;
  for (const { node, start } of texts(page)) {
    if (start + node.data.length <= offset) continue;
    const at = Math.max(0, offset - start), range = page.createRange();
    range.setStart(node, at);
    range.setEnd(node, at + 1);
    return pageOf(page, layout, range.getBoundingClientRect());
  }
  return layout.pages - 1;
}

export function pageOfFragment(page: Document, layout: Layout, fragment: string): number {
  const target = page.getElementById(fragment) ?? page.getElementsByName(fragment)[0];
  return target ? pageOf(page, layout, target.getBoundingClientRect()) : 0;
}
