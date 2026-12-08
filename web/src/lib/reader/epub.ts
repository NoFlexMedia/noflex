// SPDX-License-Identifier: AGPL-3.0-only
//
// EPUB, read in the page itself: the archive is unzipped here, each chapter
// parsed, cleaned and drawn into a shadow root in columns, one screen a page.
// Nothing is framed or fetched: the CSP allows no frames or inline styles, so
// the book's styles become constructed stylesheets and its inline `style`
// attributes are set through the CSSOM, and its images become blob URLs.
// Places are EPUB CFIs, so another reader can find them.

import { unzipSync } from "fflate";
import { excerpt, squash, type Engine, type ReaderLocation, type ReaderSettings, type SearchHit, type TocItem } from "./types.js";

const XHTML = "http://www.w3.org/1999/xhtml";
const OPS = "http://www.idpf.org/2007/ops";
const XLINK = "http://www.w3.org/1999/xlink";
const DROP = new Set(["script", "iframe", "object", "embed", "form", "input", "button", "select", "textarea", "frame", "frameset", "applet", "base", "meta", "link", "style", "title"]);
const IMAGE_TYPES: Record<string, string> = { jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png", gif: "image/gif", webp: "image/webp", svg: "image/svg+xml", avif: "image/avif", bmp: "image/bmp" };
/** A page turn's slide; a section change fades instead. */
const TURN_MS = 260;

interface Section { id: string; path: string; size: number; linear: boolean }
interface Rendered { index: number; root: HTMLElement; pages: number; texts: Text[] | null }

/** `href` against the file it appears in, as a path inside the archive. */
function resolve(from: string, href: string): string {
  const url = new URL(href, `https://epub.invalid/${from}`);
  return decodeURIComponent(url.pathname.slice(1)) + (url.hash || "");
}
const withoutHash = (path: string): string => path.split("#")[0] ?? path;
const hashOf = (path: string) => decodeURIComponent(path.split("#")[1] ?? "");

function parseXml(text: string, type: DOMParserSupportedType = "application/xml"): Document {
  const doc = new DOMParser().parseFromString(text, type);
  // An XHTML chapter that isn't well-formed still reads as HTML, as browsers read the web.
  if (doc.getElementsByTagName("parsererror").length && type !== "text/html") return new DOMParser().parseFromString(text, "text/html");
  return doc;
}

const byTag = (root: Document | Element, name: string): Element[] => [...root.getElementsByTagNameNS("*", name)];

export class EpubEngine implements Engine {
  readonly searchable = true;
  toc: TocItem[] = [];
  onlocation: ((location: ReaderLocation) => void) | null = null;
  onexternal: ((url: string) => void) | null = null;

  #files: Record<string, Uint8Array>;
  #sections: Section[] = [];
  #before: number[] = [];
  #total = 1;
  #docs = new Map<number, Document>();
  #urls = new Map<string, string>();
  #sheets = new Map<string, CSSStyleSheet>();
  #titles = new Map<string, string>();
  #fixedLayout = false;

  #host: HTMLElement | null = null;
  #shadow: ShadowRoot | null = null;
  #frame: HTMLElement | null = null;
  #base = new CSSStyleSheet();
  #user = new CSSStyleSheet();
  #settings: ReaderSettings | null = null;
  #current: Rendered | null = null;
  #page = 0;
  #width = 1;
  #resize: ResizeObserver | null = null;
  #busy: Promise<void> = Promise.resolve();
  #highlight: Range | null = null;

  constructor(data: Uint8Array) {
    this.#files = unzipSync(data);
    const container = parseXml(this.#text("META-INF/container.xml"));
    const opfPath = byTag(container, "rootfile")[0]?.getAttribute("full-path");
    if (!opfPath || !this.#files[opfPath]) throw new Error("This EPUB has no package document.");
    const opf = parseXml(this.#text(opfPath));
    const manifest = new Map<string, { path: string; type: string; props: string }>();
    for (const item of byTag(opf, "item")) {
      manifest.set(item.getAttribute("id") ?? "", { path: resolve(opfPath, item.getAttribute("href") ?? ""), type: item.getAttribute("media-type") ?? "", props: item.getAttribute("properties") ?? "" });
    }
    this.#fixedLayout = byTag(opf, "meta").some((meta) => meta.getAttribute("property") === "rendition:layout" && meta.textContent?.trim() === "pre-paginated");
    const spine = byTag(opf, "spine")[0];
    for (const ref of byTag(opf, "itemref")) {
      const id = ref.getAttribute("idref") ?? "";
      const item = manifest.get(id);
      if (!item || !this.#files[item.path] || !/html|xml|svg/.test(item.type)) continue;
      this.#sections.push({ id, path: item.path, size: Math.max(1, this.#files[item.path]!.length), linear: ref.getAttribute("linear") !== "no" });
    }
    if (!this.#sections.length) throw new Error("This EPUB has no chapters to read.");
    let sum = 0;
    for (const section of this.#sections) { this.#before.push(sum); sum += section.size; }
    this.#total = sum;

    const nav = [...manifest.values()].find((item) => item.props.split(/\s+/).includes("nav"));
    const ncx = manifest.get(spine?.getAttribute("toc") ?? "") ?? [...manifest.values()].find((item) => item.type === "application/x-dtbncx+xml");
    this.toc = (nav && this.#files[nav.path] ? this.#navToc(nav.path) : []) || [];
    if (!this.toc.length && ncx && this.#files[ncx.path]) this.toc = this.#ncxToc(ncx.path);
    for (const item of this.toc) if (!this.#titles.has(withoutHash(item.target)!)) this.#titles.set(withoutHash(item.target)!, item.label);
  }

  #text(path: string): string {
    const bytes = this.#files[path];
    if (!bytes) throw new Error(`This EPUB is missing ${path}.`);
    return new TextDecoder().decode(bytes);
  }

  #navToc(path: string): TocItem[] {
    const doc = parseXml(this.#text(path), "application/xhtml+xml");
    const navs = byTag(doc, "nav");
    const nav = navs.find((element) => (element.getAttributeNS(OPS, "type") ?? element.getAttribute("epub:type") ?? "").split(/\s+/).includes("toc")) ?? navs[0];
    const out: TocItem[] = [];
    const walk = (list: Element | undefined, depth: number) => {
      for (const li of list ? [...list.children].filter((child) => child.localName === "li") : []) {
        const link = [...li.children].find((child) => child.localName === "a" || child.localName === "span");
        const href = link?.getAttribute("href");
        const label = squash(link?.textContent ?? "");
        if (label) out.push({ label, target: href ? resolve(path, href) : "", depth });
        walk([...li.children].find((child) => child.localName === "ol"), depth + 1);
      }
    };
    walk(nav ? [...nav.children].find((child) => child.localName === "ol") : undefined, 0);
    return out.filter((item) => item.target);
  }

  #ncxToc(path: string): TocItem[] {
    const doc = parseXml(this.#text(path));
    const out: TocItem[] = [];
    const walk = (parent: Element, depth: number) => {
      for (const point of [...parent.children].filter((child) => child.localName === "navPoint")) {
        const label = squash(byTag(point, "text")[0]?.textContent ?? "");
        const src = byTag(point, "content")[0]?.getAttribute("src");
        if (label && src) out.push({ label, target: resolve(path, src), depth });
        walk(point, depth + 1);
      }
    };
    const map = byTag(doc, "navMap")[0];
    if (map) walk(map, 0);
    return out;
  }

  // ---- resources ------------------------------------------------------------------

  #url(path: string): string | null {
    const known = this.#urls.get(path);
    if (known) return known;
    const bytes = this.#files[path];
    if (!bytes) return null;
    const ext = path.split(".").pop()?.toLowerCase() ?? "";
    const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: IMAGE_TYPES[ext] ?? "application/octet-stream" }));
    this.#urls.set(path, url);
    return url;
  }

  /** A stylesheet of the book's, scoped to the chapter it's drawn in. */
  #sheet(path: string, text: string): CSSStyleSheet {
    const known = this.#sheets.get(path);
    if (known) return known;
    const css = text
      .replace(/@import[^;]*;/g, "")
      .replace(/url\(\s*(['"]?)([^'")]+)\1\s*\)/g, (whole, _quote, href: string) => {
        if (/^(data|https?|blob):/i.test(href)) return "none";
        const url = this.#url(resolve(path, href));
        return url ? `url("${url}")` : "none";
      });
    const sheet = new CSSStyleSheet();
    try { sheet.replaceSync(css); } catch { /* a sheet the browser won't parse is left out */ }
    scope(sheet.cssRules, sheet);
    this.#sheets.set(path, sheet);
    return sheet;
  }

  /** A chapter parsed and cleaned: nothing runs, nothing loads from outside, and links stay in the book. */
  #doc(index: number): Document {
    const known = this.#docs.get(index);
    if (known) return known;
    const section = this.#sections[index]!;
    // Handlers come out of the markup before it's parsed: Chrome checks an inline handler
    // against the page's CSP as it's parsed, and reports each one it blocks.
    const markup = this.#text(section.path).replace(/<[^>]+>/g, (tag) => tag.replace(/\son[a-z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, ""));
    const doc = parseXml(markup, section.path.endsWith(".html") || section.path.endsWith(".htm") ? "text/html" : "application/xhtml+xml");
    const sheets: CSSStyleSheet[] = [];
    for (const link of byTag(doc, "link")) {
      if (!/stylesheet/i.test(link.getAttribute("rel") ?? "")) continue;
      const href = resolve(section.path, link.getAttribute("href") ?? "");
      if (this.#files[href]) sheets.push(this.#sheet(href, this.#text(href)));
    }
    byTag(doc, "style").forEach((style, n) => sheets.push(this.#sheet(`${section.path}#style${n}`, style.textContent ?? "")));
    (doc as any).nfSheets = sheets;
    const body = byTag(doc, "body")[0] ?? doc.documentElement;
    for (const element of [...body.querySelectorAll("*")]) {
      const name = element.localName.toLowerCase();
      if (DROP.has(name)) {
        // A placeholder keeps the element count a CFI steps by.
        const stub = doc.createElementNS(XHTML, "span");
        stub.setAttribute("hidden", "");
        element.replaceWith(stub);
        continue;
      }
      for (const attribute of [...element.attributes]) {
        const attr = attribute.name.toLowerCase();
        if (attr.startsWith("on") || attr === "srcset") element.removeAttribute(attribute.name);
      }
      const style = element.getAttribute("style");
      if (style != null) { element.removeAttribute("style"); if (style.trim()) element.setAttribute("data-nf-style", style); }
      if (name === "a" && element.hasAttribute("href")) {
        const href = element.getAttribute("href") ?? "";
        element.setAttribute("data-href", /^[a-z][a-z0-9+.-]*:/i.test(href) ? href : resolve(section.path, href));
        element.setAttribute("href", "#");
      }
      for (const attr of ["src", "poster"]) {
        const src = element.getAttribute(attr);
        if (src == null) continue;
        const url = /^(https?|data|blob):/i.test(src) ? null : this.#url(resolve(section.path, src));
        if (url) element.setAttribute(attr, url); else element.removeAttribute(attr);
      }
      const href = element.getAttributeNS(XLINK, "href") ?? (name === "image" ? element.getAttribute("href") : null);
      if (href != null && name !== "a") {
        const url = /^(https?|data|blob):/i.test(href) ? null : this.#url(resolve(section.path, href));
        element.removeAttributeNS(XLINK, "href");
        if (url) element.setAttribute("href", url); else element.removeAttribute("href");
      }
    }
    this.#docs.set(index, doc);
    return doc;
  }

  // ---- drawing --------------------------------------------------------------------

  async start(host: HTMLElement, settings: ReaderSettings, locator: string | null, fraction: number | null): Promise<void> {
    this.#host = host;
    this.#shadow = host.shadowRoot ?? host.attachShadow({ mode: "open" });
    this.#frame = document.createElement("div");
    this.#frame.className = "nf-frame";
    this.#shadow.replaceChildren(this.#frame);
    this.#base.replaceSync(BASE_CSS);
    this.#settings = settings;
    this.#applySettings();
    this.#frame.addEventListener("click", (event) => this.#follow(event));
    let width = host.clientWidth;
    let height = host.clientHeight;
    this.#resize = new ResizeObserver(() => {
      if (host.clientWidth === width && host.clientHeight === height) return;
      width = host.clientWidth;
      height = host.clientHeight;
      void this.relayout(this.#settings!);
    });
    this.#resize.observe(host);
    const at = locator ? parseCfi(locator) : null;
    if (at) await this.#goToCfi(at);
    else if (fraction != null && fraction > 0) await this.goToFraction(fraction);
    else await this.#show(0, 0);
  }

  #applySettings(): void {
    const settings = this.#settings!;
    const host = this.#host!;
    const width = host.clientWidth;
    const columns = settings.spread && width >= 900 && host.clientHeight < width ? 2 : 1;
    const margin = Math.round(Math.max(16, Math.min(96, width * (0.03 + settings.margin * 0.035))));
    const font = { original: "inherit", serif: `"Iowan Old Style", "Palatino Linotype", Palatino, Georgia, "Times New Roman", serif`, sans: `var(--font, system-ui), system-ui, sans-serif` }[settings.font];
    // Whole pixels a column, so a hundred pages in the columns still line up with the screen.
    const column = Math.floor(width / columns);
    host.style.setProperty("--nf-page", `${column * columns}px`);
    host.style.setProperty("--nf-margin", `${margin}px`);
    host.style.setProperty("--nf-column-width", `${column - margin * 2}px`);
    host.style.setProperty("--nf-scale", String(settings.scale));
    host.style.setProperty("--nf-line", String(settings.lineHeight));
    this.#user.replaceSync(`.nf-body { font-size: calc(1.125rem * var(--nf-scale)) !important; }
      .nf-body, .nf-body :is(p, div, li, blockquote, dd, dt, span, td) { line-height: var(--nf-line) !important; }
      ${settings.font === "original" ? "" : `.nf-body, .nf-body :not(pre, code, kbd, samp, tt, svg *, math *) { font-family: ${font} !important; }`}`);
    this.#width = column * columns;
  }

  async relayout(settings: ReaderSettings): Promise<void> {
    if (!this.#current) return;
    const at = this.#cfi();
    this.#settings = settings;
    this.#applySettings();
    await this.#measure(this.#current);
    const target = at ? this.#resolveCfi(parseCfi(at)!) : null;
    this.#turn(target != null ? target : Math.min(this.#page, this.#current.pages - 1), false);
  }

  async #render(index: number): Promise<Rendered> {
    if (this.#current?.index === index) return this.#current;
    const doc = this.#doc(index);
    const body = byTag(doc, "body")[0] ?? doc.documentElement;
    const root = document.createElement("div");
    root.className = `nf-body ${body.getAttribute("class") ?? ""}`;
    if (body.id) root.id = body.id;
    for (const child of [...body.childNodes]) root.append(document.importNode(child, true));
    for (const element of root.querySelectorAll<HTMLElement>("[data-nf-style]")) {
      element.style.cssText = element.getAttribute("data-nf-style") ?? "";
      element.removeAttribute("data-nf-style");
    }
    const end = document.createElement("span");
    end.className = "nf-end";
    root.append(end);
    this.#shadow!.adoptedStyleSheets = [this.#base, ...((doc as any).nfSheets ?? []), this.#user];
    this.#frame!.classList.toggle("fixed", this.#fixedLayout);
    this.#frame!.replaceChildren(root);
    // Images take their size before the pages are counted.
    await Promise.race([Promise.all([...root.querySelectorAll("img")].map((img) => img.decode().catch(() => {}))), new Promise((done) => setTimeout(done, 2500))]);
    const rendered: Rendered = { index, root, pages: 1, texts: null };
    await this.#measure(rendered);
    this.#current = rendered;
    this.#clearHighlight();
    return rendered;
  }

  async #measure(rendered: Rendered): Promise<void> {
    await new Promise((done) => requestAnimationFrame(done));
    rendered.texts = null;
    const end = rendered.root.querySelector(".nf-end") as HTMLElement;
    const frame = this.#frame!.getBoundingClientRect();
    const x = end.getBoundingClientRect().left - frame.left;
    rendered.pages = Math.max(1, Math.floor((x - 1) / this.#width) + 1);
  }

  /** Show `page` of the chapter drawn, sliding when it's a turn within it. */
  #turn(page: number, animate: boolean): void {
    const rendered = this.#current!;
    this.#page = Math.max(0, Math.min(rendered.pages - 1, page));
    const frame = this.#frame!;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    frame.style.transition = animate && !reduced ? `transform ${TURN_MS}ms cubic-bezier(0.16, 1, 0.3, 1)` : "none";
    frame.style.transform = `translateX(${-this.#page * this.#width}px)`;
    this.#report();
  }

  async #show(index: number, page: number | "last", fade = true): Promise<void> {
    const changing = this.#current != null && this.#current.index !== index && fade;
    const out = changing ? this.#frame?.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 90, fill: "forwards" }) : null;
    if (out) await out.finished.catch(() => {});
    const rendered = await this.#render(index);
    this.#turn(page === "last" ? rendered.pages - 1 : page, false);
    out?.cancel();
    if (changing) this.#frame?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 180, easing: "ease-out" });
  }

  /** One thing at a time: a held arrow key queues turns rather than racing them. */
  #queue(task: () => Promise<void>): Promise<void> {
    this.#busy = this.#busy.then(task, task);
    return this.#busy;
  }

  next(): Promise<void> {
    return this.#queue(async () => {
      const rendered = this.#current;
      if (!rendered) return;
      if (this.#page < rendered.pages - 1) this.#turn(this.#page + 1, true);
      else if (rendered.index < this.#sections.length - 1) await this.#show(rendered.index + 1, 0);
    });
  }

  prev(): Promise<void> {
    return this.#queue(async () => {
      const rendered = this.#current;
      if (!rendered) return;
      if (this.#page > 0) this.#turn(this.#page - 1, true);
      else if (rendered.index > 0) await this.#show(rendered.index - 1, "last");
    });
  }

  goTo(target: string): Promise<void> {
    return this.#queue(async () => {
      if (target.startsWith("search:")) {
        const [, section = 0, at = 0, length = 0] = target.split(":").map(Number);
        await this.#show(section, 0);
        const range = this.#rangeAt(at, length);
        if (range) {
          this.#turn(this.#pageOf(range), false);
          this.#setHighlight(range);
        }
        return;
      }
      const index = this.#sections.findIndex((section) => section.path === withoutHash(target));
      if (index < 0) return;
      await this.#show(index, 0);
      const id = hashOf(target);
      const element = id ? this.#current!.root.querySelector(`[id="${CSS.escape(id)}"]`) ?? this.#current!.root.querySelector(`[name="${CSS.escape(id)}"]`) : null;
      if (element) this.#turn(this.#pageOfRect(element.getBoundingClientRect()), false);
    });
  }

  goToFraction(fraction: number): Promise<void> {
    return this.#queue(async () => {
      const at = Math.max(0, Math.min(1, fraction)) * this.#total;
      let index = this.#before.findLastIndex((start) => start <= at);
      if (index < 0) index = 0;
      const within = (at - this.#before[index]!) / this.#sections[index]!.size;
      const rendered = await this.#render(index);
      this.#turn(Math.min(rendered.pages - 1, Math.floor(within * rendered.pages)), false);
    });
  }

  #follow(event: MouseEvent): void {
    const link = (event.target as Element)?.closest?.("a[data-href]");
    if (!link) return;
    event.preventDefault();
    event.stopPropagation();
    const href = link.getAttribute("data-href") ?? "";
    if (/^[a-z][a-z0-9+.-]*:/i.test(href)) this.onexternal?.(href);
    else void this.goTo(href);
  }

  // ---- where we are ---------------------------------------------------------------

  #pageOfRect(rect: DOMRect): number {
    const frame = this.#frame!.getBoundingClientRect();
    return Math.max(0, Math.floor((rect.left - frame.left + 1) / this.#width));
  }

  #pageOf(range: Range): number {
    const rect = range.getClientRects()[0] ?? range.getBoundingClientRect();
    return this.#pageOfRect(rect);
  }

  #textNodes(): Text[] {
    const rendered = this.#current!;
    if (rendered.texts) return rendered.texts;
    const walker = document.createTreeWalker(rendered.root, NodeFilter.SHOW_TEXT, { acceptNode: (node) => (node.nodeValue?.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP) });
    const out: Text[] = [];
    while (walker.nextNode()) out.push(walker.currentNode as Text);
    rendered.texts = out;
    return out;
  }

  /** The first character showing on this page, as a node and an offset. */
  #firstVisible(): { node: Node; offset: number } | null {
    const texts = this.#textNodes();
    const frame = this.#frame!.getBoundingClientRect();
    const left = frame.left + this.#page * this.#width;
    const range = document.createRange();
    const rightOf = (node: Text) => { range.selectNodeContents(node); const rects = range.getClientRects(); return rects.length ? rects[rects.length - 1]!.right : -Infinity; };
    let lo = 0;
    let hi = texts.length;
    while (lo < hi) { const mid = (lo + hi) >> 1; if (rightOf(texts[mid]!) <= left + 1) lo = mid + 1; else hi = mid; }
    const node = texts[lo];
    if (!node) {
      const element = [...this.#current!.root.querySelectorAll("img, svg")].find((item) => item.getBoundingClientRect().right > left + 1);
      return element ? { node: element, offset: 0 } : null;
    }
    range.selectNodeContents(node);
    if ((range.getClientRects()[0]?.left ?? left) >= left - 1) return { node, offset: 0 };
    let a = 0;
    let b = node.length;
    while (a < b) {
      const mid = (a + b) >> 1;
      range.setStart(node, mid);
      range.setEnd(node, Math.min(node.length, mid + 1));
      const rect = range.getClientRects()[0];
      if (rect && rect.left >= left - 1) b = mid; else a = mid + 1;
    }
    return { node, offset: a };
  }

  #cfi(): string | null {
    const rendered = this.#current;
    if (!rendered) return null;
    const spot = this.#firstVisible();
    const section = this.#sections[rendered.index]!;
    const spine = `/6/${(rendered.index + 1) * 2}[${section.id}]`;
    if (!spot) return `epubcfi(${spine}!/4)`;
    return `epubcfi(${spine}!/4${cfiPath(rendered.root, spot.node, spot.offset)})`;
  }

  #report(): void {
    const rendered = this.#current;
    if (!rendered || !this.onlocation) return;
    const last = rendered.index === this.#sections.length - 1 && this.#page === rendered.pages - 1;
    const section = this.#sections[rendered.index]!;
    const fraction = last ? 1 : (this.#before[rendered.index]! + ((this.#page + 1) / rendered.pages) * section.size) / this.#total;
    const left = rendered.pages - 1 - this.#page;
    this.onlocation({
      locator: this.#cfi() ?? "",
      fraction: Math.min(1, fraction),
      section: this.#sectionTitle(rendered.index),
      detail: left === 0 ? "Last page in chapter" : left === 1 ? "1 page left in chapter" : `${left} pages left in chapter`,
      atStart: rendered.index === 0 && this.#page === 0,
      atEnd: last,
    });
  }

  /** The table of contents' name for the chapter at `index`, or the nearest one before it. */
  #sectionTitle(index: number): string {
    for (let at = index; at >= 0; at--) {
      const title = this.#titles.get(this.#sections[at]!.path);
      if (title) return title;
    }
    return "";
  }

  async #goToCfi(at: ParsedCfi): Promise<void> {
    let index = at.spine;
    if (at.spineId) {
      const byId = this.#sections.findIndex((section) => section.id === at.spineId);
      if (byId >= 0) index = byId;
    }
    if (index < 0 || index >= this.#sections.length) { await this.#show(0, 0, false); return; }
    await this.#render(index);
    this.#turn(this.#resolveCfi({ ...at, spine: index }) ?? 0, false);
  }

  #resolveCfi(at: ParsedCfi): number | null {
    const rendered = this.#current;
    if (!rendered || at.spine !== rendered.index) return null;
    const spot = resolvePath(rendered.root, at.steps, at.offset);
    if (!spot) return null;
    if (spot.node.nodeType === Node.TEXT_NODE) {
      const range = document.createRange();
      const offset = Math.min(spot.offset, (spot.node as Text).length);
      range.setStart(spot.node, offset);
      range.setEnd(spot.node, Math.min((spot.node as Text).length, offset + 1));
      return this.#pageOf(range);
    }
    return this.#pageOfRect((spot.node as Element).getBoundingClientRect());
  }

  // ---- search ---------------------------------------------------------------------

  async *search(query: string, signal: AbortSignal): AsyncGenerator<SearchHit> {
    const needle = query.trim().toLocaleLowerCase();
    if (!needle) return;
    for (let index = 0; index < this.#sections.length; index++) {
      if (signal.aborted) return;
      const doc = this.#doc(index);
      const text = (byTag(doc, "body")[0] ?? doc.documentElement).textContent ?? "";
      const haystack = text.toLocaleLowerCase();
      let from = 0;
      let found = haystack.indexOf(needle, from);
      while (found >= 0) {
        yield { target: `search:${index}:${found}:${needle.length}`, section: this.#sectionTitle(index), ...excerpt(text, found, needle.length) };
        from = found + needle.length;
        found = haystack.indexOf(needle, from);
      }
      // Hand the page back now and then, so typing stays smooth through a long book.
      if (index % 8 === 7) await new Promise((done) => setTimeout(done, 0));
    }
  }

  /** The range of the `length` characters at `at` in the drawn chapter's text. */
  #rangeAt(at: number, length: number): Range | null {
    const walker = document.createTreeWalker(this.#current!.root, NodeFilter.SHOW_TEXT);
    let seen = 0;
    const range = document.createRange();
    let started = false;
    while (walker.nextNode()) {
      const node = walker.currentNode as Text;
      const end = seen + node.length;
      if (!started && at < end) { range.setStart(node, at - seen); started = true; }
      if (started && at + length <= end) { range.setEnd(node, at + length - seen); return range; }
      seen = end;
    }
    return null;
  }

  #setHighlight(range: Range): void {
    this.#highlight = range;
    const registry = (CSS as any).highlights;
    const Highlight = (globalThis as any).Highlight;
    if (registry && Highlight) registry.set("nf-search", new Highlight(range));
  }

  #clearHighlight(): void {
    if (!this.#highlight) return;
    this.#highlight = null;
    (CSS as any).highlights?.delete("nf-search");
  }

  clearSearch(): void { this.#clearHighlight(); }

  destroy(): void {
    this.#resize?.disconnect();
    this.#clearHighlight();
    for (const url of this.#urls.values()) URL.revokeObjectURL(url);
    this.#urls.clear();
    this.#shadow?.replaceChildren();
    this.onlocation = null;
  }
}

/** The book's `html` and `body` rules apply to the chapter's root, as the chapter is drawn without either. */
function scope(rules: CSSRuleList, sheet: CSSStyleSheet | CSSGroupingRule): void {
  for (let index = rules.length - 1; index >= 0; index--) {
    const rule = rules[index]!;
    if (rule instanceof CSSFontFaceRule) { sheet.deleteRule(index); continue; }
    if (rule instanceof CSSStyleRule) {
      rule.selectorText = rule.selectorText.replace(/(^|[\s,>+~(])(html|body)(?=$|[\s,.#:[>+~)])/gi, (_whole, before, tag) => `${before}${tag.toLowerCase() === "html" ? ":host" : ".nf-body"}`);
    } else if ("cssRules" in rule) {
      scope((rule as CSSGroupingRule).cssRules, rule as CSSGroupingRule);
    }
  }
}

// ---- EPUB CFIs ----------------------------------------------------------------------

interface ParsedCfi { spine: number; spineId: string | null; steps: { index: number; id: string | null }[]; offset: number | null }

/** `epubcfi(/6/14[ch3]!/4/2/10/1:345)`: its spine item, its steps into the chapter's body, and a character offset. */
export function parseCfi(cfi: string): ParsedCfi | null {
  const match = cfi.match(/^epubcfi\((.+)\)$/);
  if (!match) return null;
  const [outer = "", inner = ""] = (match[1] ?? "").split("!");
  const step = /\/(\d+)(?:\[([^\]]*)\])?/g;
  const outerSteps = [...outer.matchAll(step)];
  const last = outerSteps.at(-1);
  if (!last) return null;
  const innerSteps = [...inner.matchAll(step)].map((found) => ({ index: Number(found[1]), id: found[2] || null }));
  // The first inner step is the body (/4) the chapter's root stands for.
  innerSteps.shift();
  const offset = inner.match(/:(\d+)(?:\[[^\]]*\])?$/);
  return { spine: Number(last[1]) / 2 - 1, spineId: last[2] || null, steps: innerSteps, offset: offset ? Number(offset[1]) : null };
}

/** The CFI steps from `root` (the body) down to `node`, and `offset` into it when it's text. */
function cfiPath(root: Element, node: Node, offset: number): string {
  const steps: string[] = [];
  let current: Node | null = node;
  if (node.nodeType === Node.TEXT_NODE) {
    const parent = node.parentNode!;
    let elements = 0;
    for (const child of parent.childNodes) { if (child === node) break; if (child.nodeType === Node.ELEMENT_NODE) elements++; }
    steps.unshift(`/${elements * 2 + 1}:${offset}`);
    current = parent;
  }
  while (current && current !== root) {
    const element = current as Element;
    const parent: Element | null = element.parentElement;
    if (!parent) break;
    const index = [...parent.children].indexOf(element);
    steps.unshift(`/${(index + 1) * 2}${element.id ? `[${element.id}]` : ""}`);
    current = parent;
  }
  return steps.join("");
}

function resolvePath(root: Element, steps: ParsedCfi["steps"], offset: number | null): { node: Node; offset: number } | null {
  let element: Element = root;
  for (const step of steps) {
    if (step.index % 2 === 1) {
      // Text after the (index - 1) / 2'th element.
      const before = (step.index - 1) / 2;
      let elements = 0;
      for (const child of element.childNodes) {
        if (child.nodeType === Node.ELEMENT_NODE) elements++;
        else if (child.nodeType === Node.TEXT_NODE && elements === before) return { node: child, offset: offset ?? 0 };
      }
      return { node: element, offset: 0 };
    }
    const byId = step.id ? root.querySelector(`[id="${CSS.escape(step.id)}"]`) : null;
    const child = byId ?? element.children[step.index / 2 - 1];
    if (!child) return { node: element, offset: 0 };
    element = child;
  }
  return { node: element, offset: 0 };
}

// ---- the reader's own rules ---------------------------------------------------------

const BASE_CSS = `
:host { display: block; position: relative; overflow: hidden; color: var(--nf-ink); background: var(--nf-paper); }
.nf-frame { position: absolute; top: 0; bottom: 0; left: 0; width: var(--nf-page, 100%); will-change: transform; }
.nf-body {
  box-sizing: border-box; height: 100%; margin: 0 !important; padding: var(--nf-top, 48px) var(--nf-margin) var(--nf-bottom, 56px) !important;
  column-width: var(--nf-column-width); column-gap: calc(var(--nf-margin) * 2); column-fill: auto;
  max-width: none !important; width: auto !important; min-height: 0 !important;
  color: var(--nf-ink) !important; background: transparent !important;
  font-size: 1.125rem; line-height: 1.6; overflow-wrap: break-word; hyphens: auto; -webkit-hyphens: auto;
  text-rendering: optimizeLegibility; font-kerning: normal;
}
.nf-body * { color: inherit; background-color: transparent !important; max-width: 100%; box-sizing: border-box; }
.nf-body a { color: var(--nf-link) !important; text-decoration-color: color-mix(in srgb, var(--nf-link) 40%, transparent); }
.nf-body img, .nf-body svg, .nf-body video { max-width: 100% !important; max-height: calc(100vh - var(--nf-top, 48px) - var(--nf-bottom, 56px) - 8px) !important; height: auto; object-fit: contain; break-inside: avoid; }
.nf-body svg { height: auto; }
.nf-body :is(h1, h2, h3, h4, h5, h6) { break-after: avoid; line-height: 1.25 !important; text-wrap: balance; }
.nf-body :is(p, li, blockquote) { orphans: 2; widows: 2; }
.nf-body pre { white-space: pre-wrap; }
.nf-body table { border-collapse: collapse; }
.nf-body hr { border: 0; border-top: 1px solid color-mix(in srgb, var(--nf-ink) 20%, transparent); }
.nf-body [hidden] { display: none !important; }
.nf-end { display: inline-block; width: 0; height: 0; }
.fixed .nf-body { display: grid; place-items: center; }
::highlight(nf-search) { background-color: var(--nf-mark); color: var(--nf-ink); }
::selection { background: var(--nf-mark); }
`;
