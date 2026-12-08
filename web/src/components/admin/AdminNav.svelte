<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import ChartBar from "phosphor-svelte/lib/ChartBar";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import Flag from "phosphor-svelte/lib/Flag";
  import Gauge from "phosphor-svelte/lib/Gauge";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import GraphicsCard from "phosphor-svelte/lib/GraphicsCard";
  import HandPointing from "phosphor-svelte/lib/HandPointing";
  import Images from "phosphor-svelte/lib/Images";
  import ListMagnifyingGlass from "phosphor-svelte/lib/ListMagnifyingGlass";
  import MonitorPlay from "phosphor-svelte/lib/MonitorPlay";
  import Plug from "phosphor-svelte/lib/Plug";
  import Books from "phosphor-svelte/lib/Books";
  import SquaresFour from "phosphor-svelte/lib/SquaresFour";
  import TerminalWindow from "phosphor-svelte/lib/TerminalWindow";
  import Users from "phosphor-svelte/lib/Users";

  /**
   * Administration's sections, grouped by what an administrator comes to do:
   * see what's going on, look after the media, look after people, tune the
   * machine. `value` is each one's `?tab=`, kept stable for links.
   */
  export const GROUPS = [
    { label: null, items: [
      { value: "overview", label: "Overview", icon: SquaresFour, about: "What needs attention, and what’s happening now." },
    ] },
    { label: "Watching", items: [
      { value: "playback", label: "Now playing", icon: MonitorPlay, about: "Streams playing now, and where skip markers come from." },
      { value: "activity", label: "Activity", icon: ChartBar, about: "What’s been watched, by whom, over time." },
      { value: "reports", label: "Reports", icon: Flag, about: "Problems people have reported with titles." },
    ] },
    { label: "Media", items: [
      { value: "libraries", label: "Libraries", icon: Books, about: "Each library’s folders, scanning and metadata." },
      { value: "indexing", label: "Scans and search", icon: ListMagnifyingGlass, about: "Scans, background work and the search index." },
      { value: "requests", label: "Requests", icon: HandPointing, about: "Approvals, Discover, and the services requests go to." },
      { value: "plugins", label: "Plugins", icon: Plug, about: "What each plugin does, its keys and connections." },
    ] },
    { label: "People", items: [
      { value: "users", label: "Users", icon: Users, about: "Accounts, invites, restrictions and sign-ins." },
      { value: "photos", label: "Photos", icon: Images, about: "Who keeps photos, how they’re stored, and the keys." },
    ] },
    { label: "Server", items: [
      { value: "transcoding", label: "Transcoding", icon: FilmStrip, about: "Converting video, its hardware, and optimized copies." },
      { value: "acceleration", label: "Acceleration", icon: GraphicsCard, about: "Graphics hardware, accelerator packs, and where models run." },
      { value: "resources", label: "Resources", icon: Gauge, about: "Load on the host, and what comes first when it’s busy." },
      { value: "server", label: "General", icon: GearSix, about: "Downloads, local network, storage and configuration." },
      { value: "logs", label: "Logs", icon: TerminalWindow, about: "What the server has been saying." },
    ] },
  ];
  export const SECTIONS = GROUPS.flatMap((group) => group.items);
  export const sectionOf = (value) => SECTIONS.find((item) => item.value === value) ?? SECTIONS[0];
</script>

<script>
  import { tick } from "svelte";
  import Compass from "phosphor-svelte/lib/Compass";
  import Badge from "$components/ui/Badge.svelte";

  /**
   * The sections as a list of links, one indicator springing to the chosen
   * one. `counts`: { [value]: { count, label?, alert? } }. `guide` is how many
   * setup steps are left, which offers the guide again. `onpick` runs after a
   * pick, for a sheet holding the list to close.
   */
  let { value, counts = {}, guide = 0, onpick = null } = $props();

  let list = $state();
  let mark = $state({ y: 0, h: 0, ready: false });
  $effect(() => {
    value;
    if (!list) return;
    const place = async () => {
      await tick();
      const active = list?.querySelector('[aria-current="page"]');
      if (active) mark = { y: active.offsetTop, h: active.offsetHeight, ready: true };
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(list);
    return () => observer.disconnect();
  });
</script>

<nav class="admin-nav" aria-label="Administration sections" bind:this={list}>
  <span class="mark" class:ready={mark.ready} style:height="{mark.h}px" style:transform="translateY({mark.y}px)" aria-hidden="true"></span>
  {#each GROUPS as group, g (g)}
    <div class="group">
      {#if group.label}<p class="eyebrow">{group.label}</p>{/if}
      {#each group.items as item (item.value)}
        {@const Glyph = item.icon}
        {@const count = counts[item.value]}
        <a href={item.value === "overview" ? "?" : `?tab=${item.value}`} aria-current={item.value === value ? "page" : undefined} data-sveltekit-replacestate data-sveltekit-noscroll data-sveltekit-keepfocus onclick={() => onpick?.()}>
          <Glyph size={18} />
          <span class="label">{item.label}</span>
          {#if count?.count}<Badge count={count.count} label={count.label} quiet={!count.alert} />{/if}
        </a>
      {/each}
    </div>
  {/each}
  <div class="group guide">
    <a href="/welcome" onclick={() => onpick?.()}>
      <Compass size={18} />
      <span class="label">Setup guide</span>
      {#if guide}<Badge count={guide} label="{guide} steps left" />{/if}
    </a>
  </div>
</nav>

<style>
  .admin-nav { position: relative; display: grid; gap: 18px; }
  .group { display: grid; gap: 2px; }
  .eyebrow { padding: 0 12px 6px; }
  a { position: relative; z-index: 1; display: flex; align-items: center; gap: 11px; height: 38px; padding: 0 12px; border-radius: var(--r-s); color: var(--text-3); font-size: 0.9rem; font-weight: 550; transition: color var(--t) var(--ease-out), background var(--t-fast); }
  a:hover { color: var(--text-2); background: var(--surface); }
  a:active { transform: scale(0.985); }
  a:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; }
  a[aria-current="page"] { color: var(--text); background: none; }
  a[aria-current="page"] :global(svg) { color: var(--accent); }
  .label { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* One highlight for the chosen section, springing between them. */
  .mark { position: absolute; top: 0; left: 0; right: 0; z-index: 0; border-radius: var(--r-s); background: var(--surface-3); box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.06); transition: transform var(--t-slow) var(--ease-spring), height var(--t-slow) var(--ease-spring); }
  .mark:not(.ready) { opacity: 0; transition: none; }
  .guide { padding-top: 14px; border-top: 1px solid var(--line); }
</style>
