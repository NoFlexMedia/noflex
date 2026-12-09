<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Books from "phosphor-svelte/lib/Books";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import Stack from "phosphor-svelte/lib/Stack";
  import Television from "phosphor-svelte/lib/Television";
  import { page } from "$app/state";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import { DropdownMenu, LinkPreview } from "bits-ui";
  import { inPhotos, isHere, placesFor, SETTINGS_HREF } from "$lib/photos/nav.js";
  import { shown } from "$lib/navigation.svelte.js";
  import { connectedServers, loadServerLibraries, servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { poll, sidebar } from "$lib/ui.svelte.js";
  import BrandMark from "$components/BrandMark.svelte";
  import ServerStatus from "$components/ServerStatus.svelte";
  import Tip from "$components/ui/Tip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import SidebarEditor from "$components/SidebarEditor.svelte";
  import MusicBar from "$components/music/player/MusicBar.svelte";
  import { pointAnchor } from "$lib/workMenu.svelte.js";

  const LIBRARY_ICON = { MOVIES: FilmStrip, SHOWS: Television, MUSIC: MusicNotes, AUDIOBOOKS: BookOpen, PHOTOS: ImageIcon, MIXED: Stack };
  // The viewer's own order, without what they've hid or can't reach (Discover
  // off, no Photos), so nothing shows empty.
  let entries = $derived(shown());

  // Right-clicking the sidebar offers to arrange it; Shift keeps the browser's own menu.
  let menu = $state({ open: false, anchor: null });
  let customizing = $state(false);
  function contextMenu(event) {
    if (event.shiftKey) return;
    event.preventDefault();
    const keyboard = event.button !== 2 || (!event.clientX && !event.clientY);
    menu = { open: true, anchor: keyboard ? event.target : pointAnchor(event.clientX, event.clientY) };
  }

  const LINKED_LIBRARIES_MS = 5 * 60_000;
  // Not only for the list below: the palette and the libraries page read these too.
  $effect(() => {
    const connected = connectedServers();
    if (!connected.length) return;
    loadServerLibraries(connected);
    return poll(() => loadServerLibraries(connected), LINKED_LIBRARIES_MS);
  });
  const libraryEntry = (library, server) => ({
    href: server ? `/libraries/${library.id}?server=${server.id}` : `/libraries/${library.id}`,
    label: library.name,
    tip: server ? `${library.name} · ${server.name}` : library.name,
    icon: LIBRARY_ICON[library.kind] ?? Books,
    // Loading a library switches to its server, which hovering mustn't do.
    noPreload: !!server || !!servers.active,
  });
  let libraryGroups = $derived.by(() => {
    const linked = connectedServers().flatMap((server) => {
      const answer = servers.libraries[server.id];
      return answer ? [{ key: server.id, heading: server.name, failed: answer.failed, entries: answer.items.map((library) => libraryEntry(library, server)) }] : [];
    });
    const own = app.libraries.length ? [{ key: "own", heading: linked.length ? app.server?.name ?? "This server" : "Libraries", failed: false, entries: app.libraries.map((library) => libraryEntry(library, null)) }] : [];
    return [...own, ...linked];
  });
  const isActive = (href) => (href === "/" ? page.url.pathname === "/" : page.url.pathname.startsWith(href.split("?")[0]));

  // While in Photos its entry opens onto Photos' own places, Google Photos'
  // sidebar inside this one; the rail shows them in a flyout instead.
  let inside = $derived(inPhotos(page.url.pathname));
  let photoPlaces = $derived(placesFor(!!app.photos.libraryId));
  let photosHere = $derived(page.url.pathname === "/photos" || page.url.pathname === "/photos/search");
</script>

{#snippet item(entry)}
  <Tip text={entry.tip ?? entry.label} side="right" contentClass="rail-tip">
    {#snippet children(props)}
      <a {...props} href={entry.href} class="item" data-sveltekit-preload-data={entry.noPreload ? "off" : undefined} aria-current={(entry.current ?? isActive(entry.href)) ? "page" : undefined} data-within={entry.within ? "" : undefined}>
        <span class="glyph"><entry.icon size={19} /></span>
        <span class="label">{entry.label}</span>
      </a>
    {/snippet}
  </Tip>
{/snippet}

{#snippet photosGroup(entry)}
  <div class="group" class:inside>
    {#if sidebar.collapsed}
      <LinkPreview.Root openDelay={150} closeDelay={200}>
        <LinkPreview.Trigger>
          {#snippet child({ props })}
            <a {...props} href={entry.href} class="item" aria-current={photosHere ? "page" : undefined} data-within={inside && !photosHere ? "" : undefined}>
              <span class="glyph"><entry.icon size={19} /></span>
              <span class="label">{entry.label}</span>
            </a>
          {/snippet}
        </LinkPreview.Trigger>
        <LinkPreview.Portal>
          <LinkPreview.Content class="nf-menu photos-flyout" side="right" align="start" sideOffset={10}>
            <a class="nf-menu-item" href={entry.href} aria-current={photosHere ? "page" : undefined}><entry.icon size={17} /><span>Photos</span></a>
            <div class="nf-menu-sep"></div>
            {#each photoPlaces as place (place.href)}
              <a class="nf-menu-item" href={place.href} aria-current={isHere(place.href, page.url.pathname) ? "page" : undefined}><place.icon size={17} /><span>{place.label}</span></a>
            {/each}
            <div class="nf-menu-sep"></div>
            <a class="nf-menu-item" href={SETTINGS_HREF}><GearSix size={17} /><span>Photos settings</span></a>
          </LinkPreview.Content>
        </LinkPreview.Portal>
      </LinkPreview.Root>
    {:else}
      {@render item({ ...entry, current: photosHere, within: inside && !photosHere })}
      {#if inside}
        <Tip text="Photos settings" side="right">
          {#snippet children(props)}
            <a {...props} class="gear" href={SETTINGS_HREF} aria-label="Photos settings"><GearSix size={16} /></a>
          {/snippet}
        </Tip>
      {/if}
    {/if}
    <div class="sub" aria-hidden={!inside || sidebar.collapsed}>
      <div class="sub-inner">
        {#each photoPlaces as place (place.href)}
          <a href={place.href} class="item sub-item" tabindex={inside && !sidebar.collapsed ? undefined : -1} aria-current={isHere(place.href, page.url.pathname) ? "page" : undefined} data-sveltekit-preload-data="hover">
            <span class="glyph"><place.icon size={16} /></span>
            <span class="label">{place.label}</span>
          </a>
        {/each}
      </div>
    </div>
  </div>
{/snippet}

<aside class="sidebar" aria-label="Primary" oncontextmenu={contextMenu}>
  <a class="brand" href="/" aria-label="NoFlex home">
    <span class="mark"><BrandMark /></span>
    <span class="wordmark">NoFlex</span>
  </a>
  <nav>
    {#each entries as entry (entry.id)}
      {#if entry.id === "photos"}{@render photosGroup(entry)}{:else}{@render item(entry)}{/if}
    {/each}
    {#if app.showLibraries}
      {#each libraryGroups as group (group.key)}
        <p class="heading"><span class="label" title={group.heading}>{group.heading}</span></p>
        {#if group.failed}<p class="away"><span class="label">Can’t reach this server</span></p>{/if}
        {#each group.entries as entry (entry.href)}{@render item(entry)}{/each}
      {/each}
    {/if}
  </nav>
  <div class="music"><MusicBar /></div>
  <div class="foot">
    {#if app.viewer?.isAdmin}{@render item({ href: "/admin", label: "Administration", icon: ShieldCheck })}{/if}
    <ServerStatus />
  </div>
</aside>

<DropdownMenu.Root bind:open={menu.open}>
  <DropdownMenu.Portal>
    <DropdownMenu.Content class="nf-menu" customAnchor={menu.anchor} align="start" sideOffset={6} collisionPadding={12} style="--menu-w: 220px">
      <MenuItem icon={SlidersHorizontal} onSelect={() => (customizing = true)}>Customize sidebar</MenuItem>
    </DropdownMenu.Content>
  </DropdownMenu.Portal>
</DropdownMenu.Root>

<Dialog bind:open={customizing} title="Customize sidebar" description="Your order and choices follow you to every device." width={560}>
  <SidebarEditor />
</Dialog>

<style>
  /* Insets that center the brand mark, icons, and status dot on the
     rail's axis, so collapsing only clips and fades — nothing moves. */
  .sidebar { --inset: calc((var(--rail-w) - 24px - 19px) / 2); position: fixed; z-index: 40; inset: 0 auto 0 0; width: var(--nav-w); display: flex; flex-direction: column; padding: 18px 12px 14px; overflow: hidden; contain: layout style; background: linear-gradient(180deg, rgb(255 255 255 / 0.018), transparent 40%), rgb(8 9 12 / 0.82); backdrop-filter: blur(24px) saturate(1.3); border-right: 1px solid var(--line); view-transition-name: chrome; }
  :global(:root[data-sidebar-motion]) .sidebar { transition: width var(--nav-t) var(--ease-out); }
  .brand { display: flex; align-items: center; gap: 11px; padding: 4px 10px 18px calc((var(--rail-w) - 24px - 30px) / 2); color: var(--accent); }
  .mark { display: grid; flex: none; transition: transform 500ms var(--ease-spring); }
  .brand:hover .mark { transform: rotate(-8deg) scale(1.06); }
  .wordmark { font-weight: 750; font-size: 1.16rem; letter-spacing: -0.03em; color: var(--text); white-space: nowrap; }
  nav { flex: 1; display: grid; align-content: start; gap: 2px; overflow-y: auto; margin: 0 -4px; padding: 0 4px; scrollbar-width: none; }
  .heading { position: relative; padding: 18px 12px 6px; font-size: 0.7rem; font-weight: 650; letter-spacing: 0.13em; text-transform: uppercase; color: var(--text-3); white-space: nowrap; }
  .heading::after { content: ""; position: absolute; left: 10px; right: 10px; top: calc(50% + 6px); height: 1px; background: var(--line); opacity: 0; transition: opacity 160ms var(--ease-out); }
  .away { padding: 2px 12px 6px; font-size: 0.78rem; color: var(--text-3); }
  .item { position: relative; display: flex; align-items: center; gap: 12px; width: 100%; height: 40px; padding: 0 12px 0 var(--inset); border-radius: 11px; color: var(--text-2); font-weight: 550; font-size: 0.92rem; transition: background var(--t) var(--ease-out), color var(--t); }
  .item:hover { background: var(--surface-2); color: var(--text); }
  .item[aria-current="page"] { background: var(--surface-3); color: var(--text); }
  .item[aria-current="page"]::before { content: ""; position: absolute; left: -12px; top: 10px; bottom: 10px; width: 3px; border-radius: 0 3px 3px 0; background: var(--accent); animation: grow 300ms var(--ease-spring); }
  @keyframes grow { from { transform: scaleY(0); } }
  .item[aria-current="page"] .glyph, .item[data-within] .glyph { color: var(--accent); }
  .item[data-within] { color: var(--text); }
  /* Photos' places, under its entry while in Photos. The rows open by height, from nothing. */
  .group { position: relative; display: grid; }
  .gear { position: absolute; right: 6px; top: 6px; display: grid; place-items: center; width: 28px; height: 28px; border-radius: 8px; color: var(--text-3); transition: background var(--t), color var(--t), opacity 180ms var(--ease-out) 90ms; }
  .gear:hover { background: var(--surface-3); color: var(--text); }
  .sub { display: grid; grid-template-rows: 0fr; opacity: 0; transition: grid-template-rows var(--t-slow) var(--ease-out), opacity var(--t) var(--ease-out); }
  .inside .sub { grid-template-rows: 1fr; opacity: 1; }
  .sub-inner { display: grid; gap: 1px; min-height: 0; overflow: hidden; padding-top: 2px; }
  .sub-item { height: 34px; padding-left: calc(var(--inset) + 14px); font-size: 0.86rem; font-weight: 520; }
  .sub-item[aria-current="page"]::before { top: 8px; bottom: 8px; }
  .sub-item .glyph { opacity: 0.85; }
  .glyph { display: grid; flex: none; transition: transform var(--t) var(--ease-spring); }
  .item:active .glyph { transform: scale(0.88); }
  .label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* Labels return once the sidebar has opened enough to hold them, and leave at once. */
  .label, .wordmark { transition: opacity 180ms var(--ease-out) 90ms; }
  .music:not(:empty) { padding: 8px 0 4px; }
  .foot { display: grid; gap: 2px; padding-top: 10px; border-top: 1px solid var(--line); }

  :global(:root[data-sidebar="collapsed"]) .label, :global(:root[data-sidebar="collapsed"]) .wordmark { opacity: 0; transition-duration: 110ms; transition-delay: 0ms; }
  :global(:root[data-sidebar="collapsed"]) .heading::after { opacity: 1; }
  :global(:root[data-sidebar="collapsed"]) .sub { grid-template-rows: 0fr; opacity: 0; }
  :global(:root[data-sidebar="collapsed"]) .gear { opacity: 0; pointer-events: none; transition-delay: 0ms; }
  :global(.photos-flyout) { --menu-w: 220px; max-height: min(var(--bits-link-preview-content-available-height, 80vh), 600px); }
  :global(.photos-flyout a[aria-current="page"]) { background: var(--surface-3); color: var(--text); }
  :global(.photos-flyout a[aria-current="page"] svg) { color: var(--accent); }
  :global(.photos-flyout a:hover) { background: var(--surface-2); color: var(--text); }
  @media (max-width: 759px) { .sidebar { display: none; } }
  @media (prefers-reduced-motion: reduce) { .label, .wordmark, .heading::after, .sub, .gear { transition: none; } }
</style>
