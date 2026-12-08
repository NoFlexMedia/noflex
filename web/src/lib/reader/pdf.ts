// SPDX-License-Identifier: AGPL-3.0-only
//
// PDF through pdf.js, a page (or two side by side) drawn to fit the screen.
// Its worker loads from this origin, as the CSP's `script-src 'self'` asks.

import * as pdfjs from "pdfjs-dist";
import workerSrc from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { excerpt, pageLocator, parsePage, squash, type Engine, type ReaderLocation, type ReaderSettings, type SearchHit, type TocItem } from "./types.js";

pdfjs.GlobalWorkerOptions.workerSrc = workerSrc;

export class PdfEngine implements Engine {
  readonly searchable = true;
  toc: TocItem[] = [];
  onlocation: ((location: ReaderLocation) => void) | null = null;
  onexternal: ((url: string) => void) | null = null;

  #doc: pdfjs.PDFDocumentProxy | null = null;
  #task: pdfjs.PDFDocumentLoadingTask | null = null;
  #data: Uint8Array;
  #host: HTMLElement | null = null;
  #settings: ReaderSettings | null = null;
  /** The first page showing, from 1. */
  #page = 1;
  #spread = 1;
  #drawn = 0;
  #resize: ResizeObserver | null = null;
  #texts = new Map<number, string>();
  #hit: { page: number; at: number; length: number } | null = null;

  constructor(data: Uint8Array) {
    this.#data = data;
  }

  get pages(): number { return this.#doc?.numPages ?? 1; }

  async start(host: HTMLElement, settings: ReaderSettings, locator: string | null, fraction: number | null): Promise<void> {
    this.#task = pdfjs.getDocument({ data: this.#data, useSystemFonts: true });
    this.#doc = await this.#task.promise;
    this.#host = host;
    this.#settings = settings;
    host.classList.add("nf-pdf");
    this.toc = await this.#outline();
    let width = host.clientWidth;
    let height = host.clientHeight;
    this.#resize = new ResizeObserver(() => {
      if (host.clientWidth === width && host.clientHeight === height) return;
      width = host.clientWidth;
      height = host.clientHeight;
      void this.relayout(this.#settings!);
    });
    this.#resize.observe(host);
    const page = parsePage(locator) ?? (fraction ? Math.max(1, Math.ceil(fraction * this.pages)) : 1);
    await this.#show(page);
  }

  async #outline(): Promise<TocItem[]> {
    const doc = this.#doc!;
    const outline = (await doc.getOutline().catch(() => null)) ?? [];
    const out: TocItem[] = [];
    const walk = async (items: any[], depth: number) => {
      for (const item of items) {
        const page = await this.#destinationPage(item.dest).catch(() => null);
        if (page) out.push({ label: squash(item.title ?? ""), target: pageLocator(page), depth });
        if (item.items?.length) await walk(item.items, depth + 1);
      }
    };
    await walk(outline, 0);
    return out;
  }

  async #destinationPage(dest: any): Promise<number | null> {
    const doc = this.#doc!;
    const explicit = typeof dest === "string" ? await doc.getDestination(dest) : dest;
    if (!Array.isArray(explicit)) return null;
    const ref = explicit[0];
    const index = typeof ref === "number" ? ref : await doc.getPageIndex(ref);
    return index + 1;
  }

  #spreadFor(): number {
    const host = this.#host!;
    return this.#settings!.spread && host.clientWidth >= 900 && host.clientWidth > host.clientHeight * 1.2 ? 2 : 1;
  }

  async #show(page: number): Promise<void> {
    const doc = this.#doc!;
    const host = this.#host!;
    this.#spread = this.#spreadFor();
    // A spread starts on an odd page after the cover, as printed books do.
    let first = Math.max(1, Math.min(doc.numPages, page));
    if (this.#spread === 2 && first > 1 && first % 2 === 1) first -= 1;
    this.#page = first;
    const draw = ++this.#drawn;
    const numbers = [first, first + 1].slice(0, this.#spread).filter((n) => n <= doc.numPages && (this.#spread === 1 || n > 1 || n === first));
    if (this.#spread === 2 && first === 1) numbers.splice(1);
    const pages = await Promise.all(numbers.map((n) => doc.getPage(n)));
    if (draw !== this.#drawn) return;
    const scale = this.#settings!.scale;
    const room = { width: (host.clientWidth - 32) / pages.length, height: host.clientHeight - 104 };
    const ratio = devicePixelRatio || 1;
    const canvases = await Promise.all(pages.map(async (pdfPage) => {
      const base = pdfPage.getViewport({ scale: 1 });
      const fit = Math.min(room.width / base.width, room.height / base.height) * scale;
      const viewport = pdfPage.getViewport({ scale: fit * ratio });
      const canvas = document.createElement("canvas");
      canvas.width = Math.floor(viewport.width);
      canvas.height = Math.floor(viewport.height);
      canvas.style.width = `${Math.floor(viewport.width / ratio)}px`;
      canvas.style.height = `${Math.floor(viewport.height / ratio)}px`;
      canvas.className = "nf-pdf-page";
      await pdfPage.render({ canvas, viewport }).promise;
      await this.#mark(canvas, pdfPage, viewport);
      return canvas;
    }));
    if (draw !== this.#drawn) return;
    const spread = document.createElement("div");
    spread.className = "nf-pdf-spread";
    spread.append(...canvases);
    host.replaceChildren(spread);
    host.classList.toggle("nf-zoomed", scale > 1);
    this.#report();
  }

  /** Box a search's match on its page, from where pdf.js says its text sits. */
  async #mark(canvas: HTMLCanvasElement, page: pdfjs.PDFPageProxy, viewport: pdfjs.PageViewport): Promise<void> {
    const hit = this.#hit;
    if (!hit || hit.page !== page.pageNumber) return;
    const content = await page.getTextContent();
    let seen = 0;
    const context = canvas.getContext("2d")!;
    for (const item of content.items as any[]) {
      const text: string = item.str ?? "";
      const start = seen;
      seen += text.length + (item.hasEOL ? 1 : 0);
      if (hit.at >= seen || hit.at + hit.length <= start) continue;
      const [x, y] = viewport.convertToViewportPoint(item.transform[4], item.transform[5]);
      const height = Math.abs(item.transform[3]) * viewport.scale;
      const width = item.width * viewport.scale;
      context.fillStyle = "rgb(255 214 0 / 0.38)";
      context.fillRect(x, y - height, width, height * 1.15);
    }
  }

  #report(): void {
    if (!this.onlocation) return;
    const last = Math.min(this.pages, this.#page + this.#spread - 1);
    const atEnd = last >= this.pages;
    const section = this.toc.findLast((item) => (parsePage(item.target) ?? Infinity) <= this.#page)?.label ?? "";
    this.onlocation({
      locator: pageLocator(this.#page),
      fraction: atEnd ? 1 : this.#page / this.pages,
      section,
      detail: last > this.#page ? `Pages ${this.#page}–${last} of ${this.pages}` : `Page ${this.#page} of ${this.pages}`,
      atStart: this.#page <= 1,
      atEnd,
    });
  }

  next(): Promise<void> {
    const step = this.#spread === 2 && this.#page === 1 ? 1 : this.#spread;
    return this.#page + step <= this.pages ? this.#show(this.#page + step) : Promise.resolve();
  }

  prev(): Promise<void> {
    return this.#page > 1 ? this.#show(Math.max(1, this.#page - this.#spread)) : Promise.resolve();
  }

  goTo(target: string): Promise<void> {
    if (target.startsWith("search:")) {
      const [, page = 1, at = 0, length = 0] = target.split(":").map(Number);
      this.#hit = { page, at, length };
      return this.#show(page);
    }
    return this.#show(parsePage(target) ?? 1);
  }

  goToFraction(fraction: number): Promise<void> {
    return this.#show(Math.max(1, Math.ceil(fraction * this.pages)));
  }

  relayout(settings: ReaderSettings): Promise<void> {
    this.#settings = settings;
    return this.#show(this.#page);
  }

  async *search(query: string, signal: AbortSignal): AsyncGenerator<SearchHit> {
    const needle = query.trim().toLocaleLowerCase();
    if (!needle || !this.#doc) return;
    for (let n = 1; n <= this.pages; n++) {
      if (signal.aborted) return;
      let text = this.#texts.get(n);
      if (text == null) {
        const content = await (await this.#doc.getPage(n)).getTextContent();
        text = (content.items as any[]).map((item) => (item.str ?? "") + (item.hasEOL ? "\n" : "")).join("");
        this.#texts.set(n, text);
      }
      const haystack = text.toLocaleLowerCase();
      for (let found = haystack.indexOf(needle); found >= 0; found = haystack.indexOf(needle, found + needle.length)) {
        yield { target: `search:${n}:${found}:${needle.length}`, section: `Page ${n}`, ...excerpt(text, found, needle.length) };
      }
    }
  }

  clearSearch(): void {
    if (!this.#hit) return;
    this.#hit = null;
    void this.#show(this.#page);
  }

  destroy(): void {
    this.#resize?.disconnect();
    this.#drawn++;
    void this.#task?.destroy();
    this.#host?.replaceChildren();
    this.onlocation = null;
  }
}
