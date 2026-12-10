<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Tabs from "$components/ui/Tabs.svelte";
  import OfflineMusic from "$components/music/offline/OfflineMusic.svelte";

  /** Music is one destination with its own tabs (DESIGN.md Music); each tab is a page of its own, so it can be linked. */
  let { children } = $props();

  const TABS = [
    { value: "/music", label: "Home" },
    { value: "/music/artists", label: "Artists" },
    { value: "/music/albums", label: "Albums" },
    { value: "/music/tracks", label: "Tracks" },
    { value: "/music/browse", label: "Browse" },
    { value: "/music/playlists", label: "Playlists" },
  ];
  let tab = $derived(TABS.findLast((item) => page.url.pathname === item.value || page.url.pathname.startsWith(`${item.value}/`))?.value ?? "/music");
  // A tab itself (not a playlist under one) shows only what's kept while that's all there is, or asked for.
  // Browse lists what the server's albums carry, so it has no downloaded counterpart.
  let kept = $derived(offline.showing && page.url.pathname !== "/music/browse" && TABS.some((item) => item.value === page.url.pathname));
</script>

<div class="page full-bleed music">
  <header class="head">
    <h1>Music</h1>
    <div class="strip"><Tabs value={tab} items={TABS} label="Music" onchange={(value) => goto(value, { noScroll: true, keepFocus: true })} /></div>
    {#if offline.any || offline.away}
      <Chip label="Downloaded" icon={DownloadSimple} size="regular" look="outline" selected={offline.showing} disabled={offline.away} title={offline.away ? "Your server can’t be reached, so only downloads show" : "Show only what’s on this device"} onclick={() => (offline.filter = !offline.filter)} />
    {/if}
  </header>
  {#if kept}
    <OfflineMusic tab={page.url.pathname.split("/")[2] ?? "home"} />
  {:else}
    {@render children()}
  {/if}
</div>

<style>
  .head { display: flex; align-items: center; gap: 12px 28px; flex-wrap: wrap; margin-bottom: 28px; }
  h1 { font-size: clamp(1.9rem, 3.2vw, 2.7rem); }
  /* The strip scrolls within the page's width rather than widening it on a phone. */
  .strip { min-width: 0; max-width: 100%; }
</style>
