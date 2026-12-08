// SPDX-License-Identifier: AGPL-3.0-only
//
// A comic book archive (CBZ): a zip of page images in name order, a page
// (or two side by side) fitted to the screen.

import { unzipSync } from "fflate";
import { naturally, pageLocator, parsePage, type Engine, type ReaderLocation, type ReaderSettings, type SearchHit, type TocItem } from "./types.js";

const TYPES: Record<string, string> = { jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png", gif: "image/gif", webp: "image/webp", avif: "image/avif", bmp: "image/bmp", jxl: "image/jxl" };

export class ComicEngine implements Engine {
  readonly searchable = false;
  readonly toc: TocItem[] = [];
  onlocation: ((location: ReaderLocation) => void) | null = null;
  onexternal: ((url: string) => void) | null = null;

  #pages: { name: string; url: string }[];
  #host: HTMLElement | null = null;
  #settings: ReaderSettings | null = null;
  #page = 1;
  #spread = 1;
  #resize: ResizeObserver | null = null;

  constructor(data: Uint8Array) {
    const files = unzipSync(data, { filter: (file) => !file.name.startsWith("__MACOSX/") && (file.name.split(".").pop()?.toLowerCase() ?? "") in TYPES });
    this.#pages = Object.keys(files).sort(naturally).map((name) => ({
      name,
      url: URL.createObjectURL(new Blob([files[name] as BlobPart], { type: TYPES[name.split(".").pop()!.toLowerCase()] })),
    }));
    if (!this.#pages.length) throw new Error("This comic has no pages.");
    // A folder per chapter, where the archive has them.
    const folders = new Map<string, number>();
    this.#pages.forEach((page, index) => {
      const folder = page.name.includes("/") ? page.name.slice(0, page.name.lastIndexOf("/")) : "";
      if (folder && !folders.has(folder)) folders.set(folder, index + 1);
    });
    if (folders.size > 1) this.toc = [...folders].map(([folder, page]) => ({ label: folder.split("/").pop() ?? folder, target: pageLocator(page), depth: 0 }));
  }

  get pages(): number { return this.#pages.length; }

  async start(host: HTMLElement, settings: ReaderSettings, locator: string | null, fraction: number | null): Promise<void> {
    this.#host = host;
    this.#settings = settings;
    host.classList.add("nf-comic");
    let width = host.clientWidth;
    this.#resize = new ResizeObserver(() => {
      if (host.clientWidth === width) return;
      width = host.clientWidth;
      void this.relayout(this.#settings!);
    });
    this.#resize.observe(host);
    await this.#show(parsePage(locator) ?? (fraction ? Math.max(1, Math.ceil(fraction * this.pages)) : 1));
  }

  async #show(page: number): Promise<void> {
    const host = this.#host!;
    this.#spread = this.#settings!.spread && host.clientWidth >= 900 && host.clientWidth > host.clientHeight * 1.2 ? 2 : 1;
    let first = Math.max(1, Math.min(this.pages, page));
    if (this.#spread === 2 && first > 1 && first % 2 === 1) first -= 1;
    this.#page = first;
    const shown = this.#spread === 2 && first > 1 ? [first, first + 1].filter((n) => n <= this.pages) : [first];
    const images = shown.map((n) => {
      const img = document.createElement("img");
      img.src = this.#pages[n - 1]!.url;
      img.alt = `Page ${n}`;
      img.className = "nf-comic-page";
      img.draggable = false;
      return img;
    });
    await Promise.all(images.map((img) => img.decode().catch(() => {})));
    const spread = document.createElement("div");
    spread.className = "nf-comic-spread";
    spread.style.setProperty("--nf-zoom", String(this.#settings!.scale));
    spread.style.setProperty("--nf-count", String(images.length));
    spread.append(...images);
    host.replaceChildren(spread);
    host.classList.toggle("nf-zoomed", this.#settings!.scale > 1);
    // The next pages are fetched from memory ahead of the turn.
    for (const n of [first + shown.length, first + shown.length + 1]) if (n <= this.pages) new Image().src = this.#pages[n - 1]!.url;
    this.#report(shown.length);
  }

  #report(count: number): void {
    const last = this.#page + count - 1;
    const atEnd = last >= this.pages;
    this.onlocation?.({
      locator: pageLocator(this.#page),
      fraction: atEnd ? 1 : this.#page / this.pages,
      section: this.toc.findLast((item) => (parsePage(item.target) ?? Infinity) <= this.#page)?.label ?? "",
      detail: count > 1 ? `Pages ${this.#page}–${last} of ${this.pages}` : `Page ${this.#page} of ${this.pages}`,
      atStart: this.#page <= 1,
      atEnd,
    });
  }

  next(): Promise<void> {
    const step = this.#spread === 2 && this.#page > 1 ? 2 : 1;
    return this.#page + step <= this.pages ? this.#show(this.#page + step) : Promise.resolve();
  }

  prev(): Promise<void> {
    return this.#page > 1 ? this.#show(this.#page - (this.#spread === 2 && this.#page > 2 ? 2 : 1)) : Promise.resolve();
  }

  goTo(target: string): Promise<void> { return this.#show(parsePage(target) ?? 1); }
  goToFraction(fraction: number): Promise<void> { return this.#show(Math.max(1, Math.ceil(fraction * this.pages))); }

  relayout(settings: ReaderSettings): Promise<void> {
    this.#settings = settings;
    return this.#show(this.#page);
  }

  async *search(): AsyncGenerator<SearchHit> {}
  clearSearch(): void {}

  destroy(): void {
    this.#resize?.disconnect();
    for (const page of this.#pages) URL.revokeObjectURL(page.url);
    this.#host?.replaceChildren();
    this.onlocation = null;
  }
}
