<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Tabs from "$components/ui/Tabs.svelte";

  /** Music is one destination with its own tabs (DESIGN.md Music); each tab is a page of its own, so it can be linked. */
  let { children } = $props();

  const TABS = [
    { value: "/music", label: "Home" },
    { value: "/music/artists", label: "Artists" },
    { value: "/music/albums", label: "Albums" },
    { value: "/music/tracks", label: "Tracks" },
    { value: "/music/playlists", label: "Playlists" },
  ];
  let tab = $derived(TABS.findLast((item) => page.url.pathname === item.value || page.url.pathname.startsWith(`${item.value}/`))?.value ?? "/music");
</script>

<div class="page full-bleed music">
  <header class="head">
    <h1>Music</h1>
    <div class="strip"><Tabs value={tab} items={TABS} label="Music" onchange={(value) => goto(value, { noScroll: true, keepFocus: true })} /></div>
  </header>
  {@render children()}
</div>

<style>
  .head { display: flex; align-items: center; gap: 12px 28px; flex-wrap: wrap; margin-bottom: 28px; }
  h1 { font-size: clamp(1.9rem, 3.2vw, 2.7rem); }
  /* The strip scrolls within the page's width rather than widening it on a phone. */
  .strip { min-width: 0; max-width: 100%; }
</style>
