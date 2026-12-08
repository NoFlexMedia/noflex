<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { onDestroy, untrack } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ArrowsIn from "phosphor-svelte/lib/ArrowsIn";
  import ArrowsOut from "phosphor-svelte/lib/ArrowsOut";
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import ListBullets from "phosphor-svelte/lib/ListBullets";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import TextAa from "phosphor-svelte/lib/TextAa";
  import X from "phosphor-svelte/lib/X";
  import { CachePolicy, MediaFilesStore, ReadingPlaceStore, ReportReadingProgressStore, WorkDetailStore } from "$houdini";
  import { fileFormat, formatLabel, readable, readingOrder } from "$lib/books.js";
  import { bytes } from "$lib/format.js";
  import { request, writeUserData } from "$lib/graphql.js";
  import { modal } from "$lib/modal.js";
  import { reading, setReading } from "$lib/reader/settings.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { motionMs, toast } from "$lib/ui.svelte.js";
  import Segmented from "$components/ui/Segmented.svelte";

  /** `fileId` picks the file to open; `restart` opens at the start, whatever was saved. */
  let { workId, fileId = null, restart = false } = $props();

  let work = $state(null);
  let file = $state(null);
  let format = $state("");
  let phase = $state("loading");
  let failure = $state("");
  let loaded = $state({ done: 0, total: 0 });
  let location = $state(null);
  // The engine draws outside Svelte; nothing here redraws when it changes.
  let engine = $state.raw(null);
  let host = $state();

  // ---- the chrome: up while it's being used, gone while reading -------------------
  let chrome = $state(true);
  let panel = $state(null);
  let hideTimer;
  const HIDE_MS = 3200;
  function wake() {
    chrome = true;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { if (!panel) chrome = false; }, HIDE_MS);
  }
  function sleepChrome() { if (!panel) { clearTimeout(hideTimer); chrome = false; } }
  const openPanel = (name) => { panel = panel === name ? null : name; chrome = true; clearTimeout(hideTimer); };
  const closePanel = () => { panel = null; wake(); };

  // ---- opening the book -----------------------------------------------------------
  async function open() {
    try {
      const detail = await request(new WorkDetailStore(), { id: workId }, { policy: CachePolicy.CacheOrNetwork });
      work = detail.work;
      if (!work) throw new Error("This book isn’t here, or you can’t open its library.");
      let chosen = null;
      for (const edition of detail.editions ?? []) {
        const media = await request(new MediaFilesStore(), { edition: edition.id, bestFor: null }, { policy: CachePolicy.NetworkOnly });
        const files = readingOrder(media.mediaFiles ?? []);
        chosen = files.find((item) => item.id === fileId) ?? (fileId ? null : files.find((item) => readable(fileFormat(item))));
        if (chosen) break;
      }
      if (!chosen) throw new Error("There’s no EPUB, PDF or CBZ of this book to open here.");
      file = chosen;
      format = fileFormat(chosen);
      if (!readable(format)) { phase = "download"; return; }
      const place = restart ? null : (await request(new ReadingPlaceStore(), { id: workId }).catch(() => null))?.work?.userData;
      const data = await download(mediaUrl(chosen.fileUrl), chosen.sizeBytes);
      engine = await engineFor(format, data);
      engine.onlocation = (next) => { location = next; queueReport(next); };
      engine.onexternal = (url) => toast(`This book links to ${new URL(url).host || url}, which opens outside NoFlex`, "info", { label: "Open", run: () => window.open(url, "_blank", "noopener,noreferrer") });
      phase = "reading";
      await new Promise((done) => requestAnimationFrame(done));
      const kept = place?.bookLocator ?? null;
      const fits = kept && (format === "epub" ? kept.startsWith("epubcfi(") : kept.startsWith("page:"));
      await engine.start(host, reading.settings, fits ? kept : null, place?.played ? null : place?.bookProgress ?? null);
      started = true;
      wake();
    } catch (cause) {
      failure = cause instanceof Error ? cause.message : String(cause);
      phase = "failed";
    }
  }

  /** The file from the server, with how much of it has arrived. Nothing else is asked. */
  async function download(url, size) {
    const response = await fetch(url);
    if (!response.ok || !response.body) throw new Error(response.status === 403 || response.status === 401 ? "This book’s link has run out — open it again." : "The book couldn’t be fetched from the server.");
    loaded = { done: 0, total: Number(response.headers.get("content-length")) || size || 0 };
    const reader = response.body.getReader();
    const chunks = [];
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      loaded = { ...loaded, done: loaded.done + value.length };
    }
    const out = new Uint8Array(loaded.done);
    let at = 0;
    for (const chunk of chunks) { out.set(chunk, at); at += chunk.length; }
    return out;
  }

  async function engineFor(kind, data) {
    if (kind === "epub") return new (await import("$lib/reader/epub.js")).EpubEngine(data);
    if (kind === "pdf") return new (await import("$lib/reader/pdf.js")).PdfEngine(data);
    return new (await import("$lib/reader/comic.js")).ComicEngine(data);
  }

  $effect(() => { workId; fileId; untrack(open); });
  onDestroy(() => { flush(); engine?.destroy(); clearTimeout(hideTimer); });

  // ---- the server's copy of the place ------------------------------------------------
  let pending = null;
  let reportTimer;
  const REPORT_MS = 1500;
  function queueReport(next) {
    pending = next;
    clearTimeout(reportTimer);
    reportTimer = setTimeout(flush, REPORT_MS);
  }
  function flush() {
    clearTimeout(reportTimer);
    const next = pending;
    pending = null;
    if (!next?.locator) return;
    request(new ReportReadingProgressStore(), { id: workId, locator: next.locator, progress: Math.round(next.fraction * 1e6) / 1e6 }).then((result) => {
      if (result?.reportReadingProgress) writeUserData(workId, result.reportReadingProgress);
    }, () => {});
  }
  function hidden() { if (document.visibilityState === "hidden") flush(); }

  // ---- turning pages ------------------------------------------------------------------
  const turn = (direction) => { if (!engine || phase !== "reading") return; panel = null; sleepChrome(); void (direction > 0 ? engine.next() : engine.prev()); };

  function keys(event) {
    if (phase !== "reading" || event.metaKey || event.ctrlKey || event.altKey) return;
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(event.target?.tagName ?? "") && event.target?.type !== "range";
    if (event.key === "Escape") { if (panel) { closePanel(); event.preventDefault(); } return; }
    if (typing) return;
    const forward = ["ArrowRight", "PageDown", "ArrowDown"].includes(event.key) || (event.key === " " && !event.shiftKey);
    const back = ["ArrowLeft", "PageUp", "ArrowUp"].includes(event.key) || (event.key === " " && event.shiftKey);
    if (forward || back) { event.preventDefault(); turn(forward ? 1 : -1); }
    else if (event.key === "t") openPanel("toc");
    else if (event.key === "/" && engine?.searchable) { event.preventDefault(); openPanel("search"); }
    else if (event.key === "f") toggleFullscreen();
  }

  // A tap at either side turns; in the middle it brings the chrome up or puts it away. A swipe turns too.
  let press = null;
  function pointerDown(event) {
    if (!event.isPrimary || event.button > 0) return;
    press = { x: event.clientX, y: event.clientY, at: Date.now() };
  }
  function pointerUp(event) {
    if (!press || !event.isPrimary) return;
    const dx = event.clientX - press.x;
    const dy = event.clientY - press.y;
    const quick = Date.now() - press.at < 600;
    press = null;
    if (getSelection()?.toString()) return;
    if (Math.abs(dx) > 48 && Math.abs(dx) > Math.abs(dy) * 1.4 && quick) { turn(dx < 0 ? 1 : -1); return; }
    if (Math.abs(dx) > 10 || Math.abs(dy) > 10) return;
    const share = event.clientX / innerWidth;
    if (share < 0.28) turn(-1);
    else if (share > 0.72) turn(1);
    else if (panel) closePanel();
    else if (chrome) sleepChrome();
    else wake();
  }
  let wheelAt = 0;
  function wheel(event) {
    if (phase !== "reading" || panel || document.querySelector(".nf-zoomed")) return;
    const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
    if (Math.abs(delta) < 12 || Date.now() - wheelAt < 350) return;
    wheelAt = Date.now();
    turn(delta > 0 ? 1 : -1);
  }
  function pointerMove(event) {
    if (event.pointerType === "mouse" && (event.clientY < 80 || event.clientY > innerHeight - 90)) wake();
  }

  // ---- settings ---------------------------------------------------------------------
  // Settings changed after the book opened lay it out again; the opening layout already used them.
  let started = $state(false);
  let relaying = false;
  let laidOut = null;
  $effect(() => {
    const settings = reading.settings;
    if (!started) return;
    if (!laidOut) laidOut = settings;
    if (settings === laidOut || relaying) return;
    // A slider's run of changes lays out once a frame, with the latest.
    relaying = true;
    requestAnimationFrame(() => { relaying = false; laidOut = reading.settings; void engine?.relayout(reading.settings); });
  });
  const THEMES = [{ value: "dark", label: "Dark" }, { value: "sepia", label: "Sepia" }, { value: "light", label: "Light" }];
  const FONTS = [{ value: "original", label: "Book’s" }, { value: "serif", label: "Serif" }, { value: "sans", label: "Sans" }];
  let paged = $derived(format === "epub");
  const SCALES = { epub: [0.8, 2], pdf: [1, 3], cbz: [1, 3] };

  // ---- the table of contents ----------------------------------------------------------
  let currentToc = $derived.by(() => {
    if (!engine || !location) return -1;
    return engine.toc.findLastIndex((item) => item.label === location.section);
  });
  async function jump(target) {
    closePanel();
    await engine?.goTo(target);
  }

  // ---- search ----------------------------------------------------------------------
  let query = $state("");
  let hits = $state([]);
  let searching = $state(false);
  let searchAbort = null;
  let searchTimer;
  function search() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(runSearch, 220);
  }
  async function runSearch() {
    searchAbort?.abort();
    const controller = new AbortController();
    searchAbort = controller;
    hits = [];
    if (query.trim().length < 2 || !engine) { engine?.clearSearch(); return; }
    searching = true;
    const found = [];
    for await (const hit of engine.search(query, controller.signal)) {
      if (controller.signal.aborted) return;
      found.push(hit);
      if (found.length % 20 === 0) hits = [...found];
      if (found.length >= 500) break;
    }
    if (controller.signal.aborted) return;
    hits = found;
    searching = false;
  }
  async function showHit(hit) {
    if (matchMedia("(max-width: 759px)").matches) panel = null;
    await engine?.goTo(hit.target);
  }

  // ---- the rest ----------------------------------------------------------------------
  let fullscreen = $state(false);
  function toggleFullscreen() {
    if (document.fullscreenElement) document.exitFullscreen?.();
    else document.documentElement.requestFullscreen?.().catch(() => {});
  }
  let scrubbing = $state(null);
  function scrub(event) { scrubbing = Number(event.currentTarget.value); }
  async function release(event) {
    const to = Number(event.currentTarget.value);
    scrubbing = null;
    await engine?.goToFraction(to);
  }
  let shownFraction = $derived(scrubbing ?? location?.fraction ?? 0);
  let backHref = $derived(`/works/${workId}`);
</script>

<svelte:window onkeydown={keys} onvisibilitychange={hidden} onpagehide={flush} />
<svelte:document onfullscreenchange={() => (fullscreen = !!document.fullscreenElement)} />
<svelte:head><title>{work?.title ?? "Reading"} · NoFlex</title></svelte:head>

<div class="reader theme-{reading.settings.theme}" class:chrome class:paged>
  {#if phase === "loading" || phase === "reading"}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="surface" onpointerdown={pointerDown} onpointerup={pointerUp} onpointermove={pointerMove} onwheel={wheel}>
      <div class="host" bind:this={host} aria-label="{work?.title ?? 'Book'}, {location?.detail ?? ''}" role="document"></div>
    </div>
  {/if}

  {#if phase === "loading"}
    <div class="center" out:fade={{ duration: motionMs(200) }}>
      <div class="opening">
        <p class="eyebrow">Opening</p>
        <h1>{work?.title ?? " "}</h1>
        {#if loaded.total}
          <div class="meter" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round((loaded.done / loaded.total) * 100)}><span style:width="{(loaded.done / loaded.total) * 100}%"></span></div>
          <small>{bytes(loaded.done)} of {bytes(loaded.total)}</small>
        {:else}<span class="spinner"></span>{/if}
      </div>
    </div>
  {:else if phase === "failed"}
    <div class="center">
      <div class="opening">
        <h1>Couldn’t open this book</h1>
        <p>{failure}</p>
        <a class="btn" href={backHref}>Back to the book</a>
      </div>
    </div>
  {:else if phase === "download"}
    <div class="center">
      <div class="opening">
        <p class="eyebrow">{formatLabel(format)}</p>
        <h1>{work?.title}</h1>
        <p>{formatLabel(format)} opens in an ebook app such as Calibre or KOReader, not in the browser.</p>
        <div class="row">
          <a class="btn light" href={mediaUrl(file.fileUrl)} download={file.path.split("/").pop()}><DownloadSimple size={17} />Download {formatLabel(format)}</a>
          <a class="btn ghost" href={backHref}>Back</a>
        </div>
      </div>
    </div>
  {/if}

  {#if phase === "reading"}
    <!-- The page's own quiet labels, while the chrome is away. -->
    <div class="quiet top" aria-hidden="true">{location?.section ?? ""}</div>
    <div class="quiet bottom" aria-hidden="true"><span>{location?.detail ?? ""}</span><span>{location ? `${Math.floor(location.fraction * 100)}%` : ""}</span></div>

    {#if chrome}
      <header class="bar top-bar" transition:fly={{ y: -16, duration: motionMs(220), easing: expoOut }}>
        <a class="icon-btn" href={backHref} aria-label="Close the book"><ArrowLeft size={20} /></a>
        <div class="title"><strong>{work?.title}</strong>{#if location?.section}<small>{location.section}</small>{/if}</div>
        <div class="tools">
          {#if engine?.toc.length}<button class="icon-btn" class:on={panel === "toc"} aria-label="Contents" aria-expanded={panel === "toc"} onclick={() => openPanel("toc")}><ListBullets size={20} /></button>{/if}
          {#if engine?.searchable}<button class="icon-btn" class:on={panel === "search"} aria-label="Search in book" aria-expanded={panel === "search"} onclick={() => openPanel("search")}><MagnifyingGlass size={20} /></button>{/if}
          <button class="icon-btn" class:on={panel === "settings"} aria-label="Reading settings" aria-expanded={panel === "settings"} onclick={() => openPanel("settings")}><TextAa size={20} /></button>
          <button class="icon-btn" aria-label={fullscreen ? "Leave full screen" : "Full screen"} onclick={toggleFullscreen}>{#if fullscreen}<ArrowsIn size={20} />{:else}<ArrowsOut size={20} />{/if}</button>
        </div>
      </header>
      <footer class="bar bottom-bar" transition:fly={{ y: 16, duration: motionMs(220), easing: expoOut }}>
        <button class="icon-btn" aria-label="Previous page" onclick={() => turn(-1)} disabled={location?.atStart}><CaretLeft size={20} /></button>
        <div class="progress">
          <input type="range" min="0" max="1" step="0.001" value={shownFraction} oninput={scrub} onchange={release} aria-label="Place in book" aria-valuetext="{Math.round(shownFraction * 100)}%" />
          <div class="labels"><span>{location?.detail ?? ""}</span><span class="tabular">{Math.floor(shownFraction * 100)}%</span></div>
        </div>
        <button class="icon-btn" aria-label="Next page" onclick={() => turn(1)} disabled={location?.atEnd}><CaretRight size={20} /></button>
      </footer>
    {/if}

    {#if panel === "toc"}
      <aside class="panel left" use:modal aria-label="Contents" transition:fly={{ x: -24, duration: motionMs(260), easing: expoOut }}>
        <div class="panel-top"><h2>Contents</h2><button class="icon-btn" aria-label="Close" onclick={closePanel}><X size={18} /></button></div>
        <ol class="toc">
          {#each engine.toc as item, index (index)}
            <li><button class:current={index === currentToc} style:--depth={item.depth} onclick={() => jump(item.target)}>{item.label}</button></li>
          {/each}
        </ol>
      </aside>
    {:else if panel === "search"}
      <aside class="panel right" use:modal aria-label="Search in book" transition:fly={{ x: 24, duration: motionMs(260), easing: expoOut }}>
        <div class="panel-top">
          <label class="search-field"><MagnifyingGlass size={17} /><input type="search" placeholder="Search this book" bind:value={query} oninput={search} {@attach (input) => input.focus()} /></label>
          <button class="icon-btn" aria-label="Close" onclick={() => { closePanel(); engine?.clearSearch(); }}><X size={18} /></button>
        </div>
        <p class="count" role="status">{#if searching}Searching…{:else if query.trim().length >= 2}{hits.length === 1 ? "1 match" : `${hits.length}${hits.length >= 500 ? "+" : ""} matches`}{/if}</p>
        <ol class="hits">
          {#each hits as hit, index (hit.target + index)}
            <li><button onclick={() => showHit(hit)}>{#if hit.section}<small>{hit.section}</small>{/if}<span>{hit.before}<mark>{hit.match}</mark>{hit.after}</span></button></li>
          {/each}
        </ol>
      </aside>
    {:else if panel === "settings"}
      <aside class="panel settings" use:modal aria-label="Reading settings" transition:fly={{ y: -12, duration: motionMs(220), easing: expoOut }}>
        <div class="setting">
          <span class="eyebrow">Theme</span>
          <div class="themes" role="radiogroup" aria-label="Theme">
            {#each THEMES as theme}
              <button role="radio" aria-checked={reading.settings.theme === theme.value} class="swatch {theme.value}" class:on={reading.settings.theme === theme.value} onclick={() => setReading({ theme: theme.value })}><span>Aa</span>{theme.label}</button>
            {/each}
          </div>
        </div>
        <div class="setting">
          <span class="eyebrow">{paged ? "Text size" : "Zoom"}</span>
          <div class="stepper">
            <button class="icon-btn sm" aria-label="Smaller" onclick={() => setReading({ scale: Math.max(SCALES[format][0], Math.round((reading.settings.scale - 0.1) * 10) / 10) })}>{paged ? "A" : "−"}</button>
            <input type="range" min={SCALES[format][0]} max={SCALES[format][1]} step="0.05" value={reading.settings.scale} oninput={(event) => setReading({ scale: Number(event.currentTarget.value) })} aria-label={paged ? "Text size" : "Zoom"} />
            <button class="icon-btn sm big" aria-label="Larger" onclick={() => setReading({ scale: Math.min(SCALES[format][1], Math.round((reading.settings.scale + 0.1) * 10) / 10) })}>{paged ? "A" : "+"}</button>
            <span class="value tabular">{Math.round(reading.settings.scale * 100)}%</span>
          </div>
        </div>
        {#if paged}
          <div class="setting">
            <span class="eyebrow">Font</span>
            <Segmented value={reading.settings.font} items={FONTS} label="Font" size="sm" onchange={(value) => setReading({ font: value })} />
          </div>
          <div class="setting">
            <span class="eyebrow">Line spacing</span>
            <div class="stepper"><input type="range" min="1.2" max="2.2" step="0.1" value={reading.settings.lineHeight} oninput={(event) => setReading({ lineHeight: Number(event.currentTarget.value) })} aria-label="Line spacing" /><span class="value tabular">{reading.settings.lineHeight.toFixed(1)}</span></div>
          </div>
          <div class="setting">
            <span class="eyebrow">Margins</span>
            <Segmented value={String(reading.settings.margin)} items={[{ value: "0", label: "Narrow" }, { value: "1", label: "Normal" }, { value: "2", label: "Wide" }]} label="Margins" size="sm" onchange={(value) => setReading({ margin: Number(value) })} />
          </div>
        {/if}
        <label class="setting check-row"><span>Two pages side by side on wide screens</span><input type="checkbox" class="switch" checked={reading.settings.spread} onchange={(event) => setReading({ spread: event.currentTarget.checked })} /></label>
      </aside>
    {/if}
  {/if}
</div>

<style>
  .reader { --paper: var(--paper-dark); --ink: var(--paper-dark-ink); --link: var(--paper-dark-link); position: fixed; inset: 0; z-index: 30; background: var(--paper); color: var(--ink); transition: background var(--t-slow) var(--ease-out), color var(--t-slow) var(--ease-out); }
  .theme-sepia { --paper: var(--paper-sepia); --ink: var(--paper-sepia-ink); --link: var(--paper-sepia-link); }
  .theme-light { --paper: var(--paper-light); --ink: var(--paper-light-ink); --link: var(--paper-light-link); }
  .surface { position: absolute; inset: 0; touch-action: pan-y pinch-zoom; user-select: text; }
  .host { position: absolute; inset: 0; --nf-paper: var(--paper); --nf-ink: var(--ink); --nf-link: var(--link); --nf-mark: var(--paper-mark); }
  .reader:not(.paged) .host { display: grid; place-items: center; overflow: auto; }
  .host :global(.nf-pdf-spread), .host :global(.nf-comic-spread) { display: flex; gap: 2px; align-items: center; justify-content: center; padding: 52px 16px; min-height: 100%; }
  .host :global(.nf-pdf-page) { box-shadow: 0 10px 40px -10px rgb(0 0 0 / 0.5); background: #fff; }
  /* A page fills the height, or its share of the width in a spread, and zoom grows it past both. */
  .host :global(.nf-comic-page) { height: calc((100dvh - 104px) * var(--nf-zoom, 1)); width: auto; max-width: calc((100vw - 36px) / var(--nf-count, 1) * var(--nf-zoom, 1)); object-fit: contain; box-shadow: 0 10px 40px -10px rgb(0 0 0 / 0.5); }
  .host:global(.nf-zoomed) { place-items: start center; }
  .quiet { position: absolute; left: 0; right: 0; padding: 0 clamp(16px, 4vw, 48px); font-size: 0.76rem; letter-spacing: 0.02em; color: color-mix(in srgb, var(--ink) 45%, transparent); pointer-events: none; display: flex; justify-content: space-between; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; transition: opacity var(--t); }
  .quiet.top { top: 18px; justify-content: center; }
  .quiet.bottom { bottom: 18px; font-variant-numeric: tabular-nums; }
  .chrome .quiet { opacity: 0; }
  .bar { position: absolute; left: 0; right: 0; z-index: 2; display: flex; align-items: center; gap: 12px; padding: 10px clamp(10px, 2vw, 20px); background: var(--bg-overlay); color: var(--text); backdrop-filter: blur(20px) saturate(1.3); }
  .top-bar { top: 0; padding-top: max(10px, env(safe-area-inset-top)); border-bottom: 1px solid var(--line); }
  .bottom-bar { bottom: 0; padding-bottom: max(10px, env(safe-area-inset-bottom)); border-top: 1px solid var(--line); }
  .title { flex: 1; display: grid; min-width: 0; text-align: center; }
  .title strong { font-size: 0.92rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .title small { color: var(--text-3); font-size: 0.78rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tools { display: flex; gap: 2px; }
  .icon-btn.on { color: var(--accent); background: var(--accent-soft); }
  .progress { flex: 1; display: grid; gap: 2px; }
  .progress input { width: 100%; accent-color: var(--accent); }
  .labels { display: flex; justify-content: space-between; color: var(--text-3); font-size: 0.76rem; }
  .center { position: absolute; inset: 0; display: grid; place-items: center; padding: 24px; z-index: 3; background: var(--paper); }
  .opening { display: grid; justify-items: center; gap: 12px; text-align: center; max-width: 440px; }
  .opening h1 { font-size: clamp(1.4rem, 3vw, 2rem); font-weight: 700; letter-spacing: -0.03em; text-wrap: balance; }
  .opening p { color: color-mix(in srgb, var(--ink) 70%, transparent); }
  .opening small { color: color-mix(in srgb, var(--ink) 55%, transparent); font-variant-numeric: tabular-nums; }
  .meter { width: 220px; height: 3px; border-radius: 3px; background: color-mix(in srgb, var(--ink) 15%, transparent); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width 200ms linear; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; justify-content: center; }
  .panel { position: absolute; z-index: 3; display: grid; grid-template-rows: auto auto minmax(0, 1fr); align-content: start; gap: 6px; background: var(--bg-raised); color: var(--text); border: 1px solid var(--line); box-shadow: var(--shadow-3); backdrop-filter: blur(24px); }
  .panel.left, .panel.right { top: 64px; bottom: 76px; width: min(380px, calc(100vw - 24px)); border-radius: var(--r-l); padding: 14px 10px 10px; }
  .panel.left { left: 12px; grid-template-rows: auto minmax(0, 1fr); }
  .panel.right { right: 12px; }
  .panel-top { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 0 4px 6px; }
  .panel-top h2 { font-size: 1rem; }
  .toc, .hits { list-style: none; margin: 0; padding: 0; overflow-y: auto; scrollbar-width: thin; }
  .toc button { display: block; width: 100%; text-align: left; padding: 9px 12px 9px calc(12px + var(--depth) * 16px); border-radius: var(--r-s); font-size: 0.9rem; color: var(--text-2); transition: background var(--t), color var(--t); }
  .toc button:hover { background: var(--surface-2); color: var(--text); }
  .toc button.current { color: var(--accent); background: var(--accent-soft); font-weight: 600; }
  .search-field { flex: 1; display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 12px; border-radius: 99px; background: var(--surface-2); color: var(--text-3); }
  .search-field input { flex: 1; background: none; border: 0; outline: none; color: var(--text); font: inherit; }
  .count { padding: 0 8px; font-size: 0.8rem; color: var(--text-3); min-height: 1.2em; }
  .hits button { display: grid; gap: 2px; width: 100%; text-align: left; padding: 10px 12px; border-radius: var(--r-s); font-size: 0.86rem; color: var(--text-2); line-height: 1.45; transition: background var(--t); }
  .hits button:hover { background: var(--surface-2); }
  .hits small { color: var(--text-3); font-size: 0.74rem; }
  mark { background: var(--accent-soft); color: var(--accent); border-radius: 3px; padding: 0 1px; }
  .panel.settings { top: 64px; right: 12px; width: min(360px, calc(100vw - 24px)); grid-template-rows: none; gap: 18px; padding: 18px; border-radius: var(--r-l); }
  .setting { display: grid; gap: 8px; }
  .themes { display: grid; grid-template-columns: repeat(3, 1fr); gap: 8px; }
  .swatch { display: grid; justify-items: center; gap: 4px; padding: 10px 6px 8px; border-radius: var(--r); font-size: 0.78rem; font-weight: 600; border: 2px solid transparent; transition: border-color var(--t), transform var(--t-release) var(--ease-spring); }
  .swatch span { font-size: 1.2rem; font-weight: 700; font-family: Georgia, serif; }
  .swatch.dark { background: var(--paper-dark); color: var(--paper-dark-ink); }
  .swatch.sepia { background: var(--paper-sepia); color: var(--paper-sepia-ink); }
  .swatch.light { background: var(--paper-light); color: var(--paper-light-ink); }
  .swatch.on { border-color: var(--accent); }
  .swatch:active { transform: scale(var(--press)); }
  .stepper { display: grid; grid-template-columns: auto 1fr auto auto; align-items: center; gap: 10px; }
  .stepper input { width: 100%; accent-color: var(--accent); }
  .stepper .big { font-size: 1.2rem; }
  .stepper:not(:has(button)) { grid-template-columns: 1fr auto; }
  .value { color: var(--text-3); font-size: 0.8rem; min-width: 38px; text-align: right; }
  .check-row { grid-template-columns: 1fr auto; align-items: center; font-size: 0.88rem; color: var(--text-2); }
  @media (max-width: 759px) {
    .panel.left, .panel.right, .panel.settings { left: 8px; right: 8px; width: auto; top: auto; bottom: 84px; max-height: 70dvh; }
  }
</style>
