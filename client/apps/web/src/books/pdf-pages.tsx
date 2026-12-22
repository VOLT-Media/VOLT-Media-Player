import { useEffect, useRef, useState } from "react";
import { getDocument, GlobalWorkerOptions, RenderingCancelledException, type PDFDocumentProxy } from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { t } from "@volt/web-foundation";
import type { BookContentsEntry } from "./api";
import { useNumberedPages } from "./picture-pages";
import type { PagesProps } from "./reader";

GlobalWorkerOptions.workerSrc = workerUrl;
/** Copied into the build by vite.config.ts: fonts and decoders that some files need. */
const SUPPORT = `${import.meta.env.BASE_URL}pdfjs/`;
/** More pixels than this make phones drop the page. */
const MOST_PIXELS = 16_000_000;

type Outline = NonNullable<Awaited<ReturnType<PDFDocumentProxy["getOutline"]>>>;

export default function PdfPages(props: PagesProps & { zoom: number; onContents: (contents: BookContentsEntry[]) => void }) {
  const { opened, zoom, onError, onContents } = props;
  const [pdf, setPdf] = useState<PDFDocumentProxy | null>(null);
  const outline = useRef<Outline>([]);
  const url = opened.parts[0].url;
  useEffect(() => {
    const loading = getDocument({ url, cMapUrl: `${SUPPORT}cmaps/`, cMapPacked: true, standardFontDataUrl: `${SUPPORT}standard_fonts/`, wasmUrl: `${SUPPORT}wasm/`, enableXfa: false });
    let active = true;
    loading.promise.then(async document => {
      if (!active) return;
      setPdf(document);
      outline.current = await document.getOutline().catch(() => null) ?? [];
      if (active) onContents(outline.current.map((item, section) => ({ title: item.title, section, fragment: null, depth: 0 })));
    }).catch(() => { if (active) onError(); });
    return () => { active = false; void loading.destroy(); };
  }, [url]);
  if (!pdf) return null;
  return <PdfDocument {...props} pdf={pdf} zoom={zoom} contentsPage={async index => {
    const target = outline.current[index]?.dest;
    const place = typeof target === "string" ? await pdf.getDestination(target) : target;
    if (!place) return null;
    return typeof place[0] === "number" ? place[0] : pdf.getPageIndex(place[0]);
  }} />;
}

function PdfDocument({ pdf, zoom, contentsPage, ...props }: PagesProps & { pdf: PDFDocumentProxy; zoom: number; contentsPage: (index: number) => Promise<number | null> }) {
  const page = useNumberedPages(props, pdf.numPages, contentsPage);
  const holder = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  useEffect(() => {
    const node = holder.current!;
    const measure = () => setSize({ width: node.clientWidth, height: node.clientHeight });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (!size.width) return;
    let active = true, stop = () => {};
    void pdf.getPage(page + 1).then(async sheet => {
      if (!active || !canvas.current) return;
      const plain = sheet.getViewport({ scale: 1 });
      const fit = Math.min(size.width / plain.width, size.height / plain.height) * zoom;
      const shown = sheet.getViewport({ scale: fit });
      const density = Math.min(window.devicePixelRatio || 1, Math.sqrt(MOST_PIXELS / (shown.width * shown.height)));
      // Drawn aside first, so turning a page never shows an empty one.
      const drawing = document.createElement("canvas");
      drawing.width = Math.floor(shown.width * density);
      drawing.height = Math.floor(shown.height * density);
      const task = sheet.render({ canvas: drawing, viewport: sheet.getViewport({ scale: fit * density }) });
      stop = () => task.cancel();
      await task.promise;
      if (!active || !canvas.current) return;
      canvas.current.width = drawing.width;
      canvas.current.height = drawing.height;
      canvas.current.style.width = `${shown.width}px`;
      canvas.current.style.height = `${shown.height}px`;
      canvas.current.getContext("2d")?.drawImage(drawing, 0, 0);
      canvas.current.dataset.page = String(page + 1);
      holder.current?.scrollTo(0, 0);
    }).catch(error => { if (active && !(error instanceof RenderingCancelledException)) props.onError(); });
    return () => { active = false; stop(); };
  }, [pdf, page, zoom, size]);
  return <div className="reader-sheet" ref={holder}><canvas ref={canvas} role="img" aria-label={t("{title}, page {page}", { title: props.opened.book.title, page: page + 1 })} /></div>;
}
