<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import Plus from "phosphor-svelte/lib/Plus";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { app } from "$lib/session.svelte.js";

  /** Home with nothing on it yet. `scans` is the page's `ScanWatch`. */
  let { scans } = $props();

  let libraries = $derived(app.libraries);
  let running = $derived(libraries.filter((library) => scans.byLibrary[library.id]?.state === "RUNNING"));
  let failed = $derived(libraries.filter((library) => scans.byLibrary[library.id]?.state === "FAILED"));
  let starting = $state(false);

  const names = (list) => new Intl.ListFormat(undefined, { type: "conjunction" }).format(list.map((library) => library.name));

  async function scanAll() {
    starting = true;
    await Promise.all(libraries.map((library) => scans.start(library.id)));
    starting = false;
  }
</script>

<section class="welcome fade-up">
  <span class="glyph" class:failed={!running.length && failed.length}>
    {#if running.length}<span class="spinner"></span>{:else if failed.length}<WarningCircle size={28} />{:else}<Sparkle size={28} />{/if}
  </span>
  <h1>Welcome, {app.viewer.name}.</h1>
  {#if !app.viewer.isAdmin}
    <p>Nothing has been shared with you yet. Ask the server’s administrator to grant you a library.</p>
  {:else if !libraries.length}
    <p>Let’s add your first library. Tell NoFlex what kind of media you have and where it lives on the server — it finds the titles, artwork and details for you.</p>
    <div class="row">
      <a class="btn primary lg" href="/welcome?step=libraries"><Plus size={18} />Add your first library</a>
      {#if !app.setup.finished}<a class="btn ghost lg" href="/welcome">Take the setup guide</a>{/if}
    </div>
  {:else if running.length}
    <p role="status">Scanning {names(running)}. Titles appear here as they’re found; a large collection can take a while.</p>
    <div class="row"><a class="btn ghost" href="/admin?tab=indexing">Follow along in Administration<ArrowRight size={16} /></a></div>
  {:else if failed.length}
    <p role="alert">The scan of {names(failed)} didn’t finish: {scans.byLibrary[failed[0].id].error ?? "unknown error"}.</p>
    <div class="row">
      <button class="btn primary lg" disabled={starting} onclick={scanAll}>{#if starting}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={18} />{/if}Scan again</button>
      <a class="btn ghost lg" href="/admin?tab=libraries">Check the library’s folders</a>
    </div>
  {:else}
    <p>Your {libraries.length === 1 ? "library is" : "libraries are"} empty so far. Once media is in place, scan for it. If a scan finds nothing, check the folders point at your media and that the server can read them.</p>
    <div class="row">
      <button class="btn primary lg" disabled={starting} onclick={scanAll}>{#if starting}<span class="spinner sm"></span>{:else}<ArrowsClockwise size={18} />{/if}Scan now</button>
      <a class="btn ghost lg" href="/admin?tab=libraries">Manage libraries</a>
    </div>
  {/if}
</section>

<style>
  .welcome { display: grid; justify-items: start; gap: 16px; max-width: 640px; padding: clamp(48px, 14vh, 140px) 0; }
  .glyph { display: grid; place-items: center; width: 64px; height: 64px; border-radius: 20px; background: var(--accent-soft); color: var(--accent); }
  .glyph.failed { background: var(--danger-soft); color: var(--danger); }
  h1 { font-size: clamp(2.2rem, 4.6vw, 3.6rem); letter-spacing: -0.04em; }
  p { font-size: 1.06rem; color: var(--text-2); }
  .row { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 4px; }
</style>
