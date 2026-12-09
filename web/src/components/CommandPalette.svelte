<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { kindLabel as workKindLabel } from "$lib/books.js";
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Books from "phosphor-svelte/lib/Books";
  import Broadcast from "phosphor-svelte/lib/Broadcast";
  import CardsThree from "phosphor-svelte/lib/CardsThree";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import House from "phosphor-svelte/lib/House";
  import ImagesIcon from "phosphor-svelte/lib/Images";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import User from "phosphor-svelte/lib/User";
  import { goto, pushState } from "$app/navigation";
  import { page } from "$app/state";
  import { Dialog } from "bits-ui";
  import { fade, scale } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import { graphql } from "$houdini";
  import { fetchQuery } from "$lib/graphql.js";
  import { kindLabel, PhotoFinder, searchesPhotos } from "$lib/photos/find.svelte.js";
  import { COLLECTIONS, inPhotos, placesFor, SETTINGS_HREF } from "$lib/photos/nav.js";
  import { subtitleFor } from "$lib/playback.svelte.js";
  import { connectedServers, servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { titleCase } from "$format";
  import Artwork from "$components/Artwork.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  let { open = $bindable(false) } = $props();
  let text = $state("");
  let active = $state(0);
  let list = $state();

  // A newer keystroke supersedes the search in flight.
  const quickSearch = graphql(`
    query QuickSearch($text: String!) @dedupe(cancelFirst: true, match: Operation) {
      search(text: $text, mode: HYBRID, first: 8) { nodes { id work { ...WorkCard } } }
    }
  `);
  let query = $derived(text.trim());
  let results = $derived(query.length >= 2 ? ($quickSearch.data?.search.nodes ?? []).filter((hit) => hit.work).slice(0, 7) : []);
  let loading = $derived(query.length >= 2 && ($quickSearch.fetching || $quickSearch.variables?.text !== query));

  // Opened in Photos, photos come first and Enter searches them; elsewhere
  // they're a short section after titles, for whoever has any.
  let inside = $derived(inPhotos(page.url.pathname));
  // Enter searches photos from inside Photos, for whoever has some of their own.
  let photoFirst = $derived(inside && !!app.photos.libraryId);
  let withPhotos = $derived(searchesPhotos());
  let photoPlaces = $derived(app.photos.libraryId || app.photos.canCreate || app.photos.shared
    ? [
      { label: "Photos", href: "/photos", icon: ImagesIcon },
      ...placesFor(!!app.photos.libraryId).map((place) => ({ label: place.label, href: place.href, icon: place.icon, hint: "Photos" })),
      { label: "Photos collections", href: COLLECTIONS.href, icon: COLLECTIONS.icon },
      { label: "Photos settings", href: SETTINGS_HREF, icon: GearSix, hint: "Account" },
    ]
    : []);
  const finder = new PhotoFinder();
  let photoQuery = $derived(withPhotos && query.length >= 2 && finder.answered === query);
  let photoHits = $derived(photoQuery ? finder.hits.slice(0, inside ? 8 : 4) : []);
  let collectionHits = $derived(photoQuery ? finder.collections.slice(0, inside ? 6 : 3) : []);
  $effect(() => {
    const next = query;
    if (!open || !withPhotos || next.length < 2) return;
    const timer = setTimeout(() => { void finder.find(next, { photos: 8, named: 6 }); }, 200);
    return () => clearTimeout(timer);
  });
  $effect(() => { if (!open) finder.forget(); });

  let pages = $derived([
    { label: "Home", href: "/", icon: House },
    { label: "Search everything", href: "/search", icon: MagnifyingGlass },
    { label: "Collections & playlists", href: "/collections", icon: CardsThree },
    { label: "Watch together", href: "/watch-rooms", icon: Broadcast },
    { label: "Account", href: "/account", icon: User },
    ...(inside ? [] : photoPlaces.filter((entry) => entry.href === "/photos" || entry.href === SETTINGS_HREF)),
    ...(app.viewer?.isAdmin ? [{ label: "Administration", href: "/admin", icon: ShieldCheck }] : []),
    ...app.libraries.map((library) => ({ label: library.name, href: `/libraries/${library.id}`, icon: Books, hint: titleCase(library.kind) })),
    ...connectedServers().flatMap((server) => (servers.libraries[server.id]?.items ?? []).map((library) => ({ label: library.name, href: `/libraries/${library.id}?server=${server.id}`, icon: Books, hint: `${titleCase(library.kind)} · ${server.name}` }))),
  ]);
  // In Photos its own places lead, and the rest of the app's follow.
  let jumps = $derived(inside ? [...photoPlaces, ...pages.filter((entry) => !photoPlaces.some((own) => own.href === entry.href))] : [...pages, ...photoPlaces.filter((entry) => !pages.some((own) => own.href === entry.href))]);
  let commands = $derived(query ? jumps.filter((entry) => entry.label.toLowerCase().includes(query.toLowerCase())).slice(0, 4) : jumps.slice(0, inside ? 8 : 6));
  let searchPhotos = $derived(query.length >= 2 && app.photos.libraryId ? [{ kind: "photo-search", href: `/photos/search?q=${encodeURIComponent(query)}`, group: "Photos" }] : []);
  let photoEntries = $derived([
    ...photoHits.map((hit) => ({ kind: "photo", asset: hit.asset, href: `/photos/search?q=${encodeURIComponent(query)}`, group: "Photos" })),
    ...collectionHits.map((hit) => ({ kind: "collection", hit, href: hit.href, group: "Photos" })),
    ...searchPhotos,
  ]);
  let titleEntries = $derived(results.map((hit) => ({ kind: "work", work: hit.work, href: `/works/${hit.work.id}`, group: "Titles" })));
  let entries = $derived([
    ...(inside ? [...photoEntries, ...titleEntries] : [...titleEntries, ...photoEntries]),
    ...commands.map((entry) => ({ kind: "page", ...entry, group: query ? "Go to" : "Jump to" })),
  ]);

  // While something's typed, no row is picked until the arrows pick one, and Enter searches.
  $effect(() => {
    const next = query;
    active = next ? -1 : 0;
    if (next.length < 2) return;
    const timer = setTimeout(() => { fetchQuery(quickSearch, { text: next }); }, 160);
    return () => clearTimeout(timer);
  });

  $effect(() => { if (!open) text = ""; });

  /** The search Enter runs: Photos' own inside Photos, everything's elsewhere. */
  function searchAll() {
    if (!query) return;
    open = false;
    goto(photoFirst ? `/photos/search?q=${encodeURIComponent(query)}` : `/search?q=${encodeURIComponent(query)}`);
  }

  async function choose(entry) {
    if (!entry) return searchAll();
    open = false;
    await goto(entry.href);
    // A photo opens over its search's results, which Back closes.
    if (entry.kind === "photo") pushState("", { photo: entry.asset.workId });
  }

  function key(event) {
    const count = entries.length;
    if (event.key === "ArrowDown") { event.preventDefault(); if (count) active = (active + 1) % count; scrollActive(); }
    else if (event.key === "ArrowUp") { event.preventDefault(); if (count) active = active <= 0 ? count - 1 : active - 1; scrollActive(); }
    else if (event.key === "Enter") { event.preventDefault(); choose(event.metaKey || event.ctrlKey ? null : entries[active]); }
  }
  function scrollActive() {
    requestAnimationFrame(() => list?.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" }));
  }
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay forceMount>
      {#snippet child({ props, open })}{#if open}<div {...props} class="overlay" transition:fade={{ duration: motionMs(200) }}></div>{/if}{/snippet}
    </Dialog.Overlay>
    <Dialog.Content forceMount>
      {#snippet child({ props, open })}
        {#if open}
          <div {...props} class="palette" in:scale={{ start: 0.96, duration: motionMs(280), easing: expoOut }} out:scale={{ start: 0.97, duration: motionMs(160), easing: expoOut }}>
            <Dialog.Title class="sr-only">Search and jump</Dialog.Title>
            <div class="input">
              <MagnifyingGlass size={20} />
              <!-- svelte-ignore a11y_autofocus -->
              <input bind:value={text} onkeydown={key} placeholder={photoFirst ? "Search your photos — or jump anywhere" : "Search titles, people, moods — or jump anywhere"} autocomplete="off" spellcheck="false" autofocus aria-controls="palette-list" aria-activedescendant={active >= 0 ? `palette-${active}` : undefined} role="combobox" aria-expanded="true" />
              <VoiceButton bind:value={text} label="Search" />
              {#if loading || (withPhotos && query.length >= 2 && finder.loading)}<span class="spinner sm"></span>{:else}<kbd>esc</kbd>{/if}
            </div>
            <ul id="palette-list" role="listbox" bind:this={list}>
              {#each entries as entry, index (`${entry.href}\0${index}`)}
                {#if entry.group !== entries[index - 1]?.group}<li class="group" role="presentation">{entry.group}</li>{/if}
                <li id="palette-{index}" role="option" aria-selected={index === active} data-active={index === active} class:photo={entry.kind === "photo"}>
                  <a href={entry.href} onclick={(event) => { event.preventDefault(); choose(entry); }} onpointermove={() => (active = index)} aria-label={entry.kind === "photo" ? "Photo" : undefined}>
                    {#if entry.kind === "photo"}
                      <img src={mediaUrl(entry.asset.thumbUrl)} alt="" />
                    {:else if entry.kind === "collection"}
                      {#if entry.hit.face}<span class="face"><FaceCover cover={entry.hit.face} kind={entry.hit.kind === "pet" ? "PET" : "FACE"} size={34} /></span>
                      {:else}<span class="icon cover">{#if entry.hit.thumbUrl}<img src={mediaUrl(entry.hit.thumbUrl)} alt="" />{/if}</span>{/if}
                      <span class="text"><strong>{entry.hit.name}</strong><small>{kindLabel(entry.hit)}{entry.hit.count != null ? ` · ${entry.hit.count} ${entry.hit.count === 1 ? "photo" : "photos"}` : ""}</small></span>
                    {:else if entry.kind === "photo-search"}
                      <span class="icon"><MagnifyingGlass size={18} /></span>
                      <span class="text"><strong>Search photos for “{query}”</strong>{#if photoFirst}<small>Enter</small>{/if}</span>
                    {:else if entry.kind === "work"}
                      <span class="thumb"><Artwork work={entry.work} width={36} /></span>
                      <span class="text"><strong>{entry.work.title}</strong><small>{[subtitleFor(entry.work), workKindLabel(entry.work.kind)].filter(Boolean).join(" · ")}</small></span>
                    {:else}
                      <span class="icon"><entry.icon size={18} /></span>
                      <span class="text"><strong>{entry.label}</strong>{#if entry.hint}<small>{entry.hint}</small>{/if}</span>
                    {/if}
                    <ArrowRight size={16} />
                  </a>
                </li>
              {/each}
              {#if query.length >= 2 && !loading && !results.length && !photoEntries.length}<li class="none" role="presentation">Nothing matches “{query}”. Enter searches everything.</li>{/if}
            </ul>
            <footer><span><kbd>↑</kbd><kbd>↓</kbd> pick</span><span><kbd>↵</kbd> {active >= 0 ? "open" : photoFirst ? "search photos" : "search"}</span>{#if active >= 0}<span><kbd>ctrl</kbd><kbd>↵</kbd> {photoFirst ? "search photos" : "all results"}</span>{/if}</footer>
          </div>
        {/if}
      {/snippet}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  .overlay { position: fixed; inset: 0; z-index: 85; background: rgb(3 4 6 / 0.6); backdrop-filter: blur(10px); }
  .palette { position: fixed; z-index: 86; left: 50%; top: min(14vh, 120px); translate: -50% 0; width: min(640px, calc(100vw - 24px)); border-radius: 22px; background: rgb(20 22 28 / 0.94); backdrop-filter: blur(24px) saturate(1.6); border: 1px solid var(--line-strong); box-shadow: var(--shadow-3), 0 0 0 1px rgb(0 0 0 / 0.4); overflow: hidden; outline: none; }
  .input { display: flex; align-items: center; gap: 12px; padding: 0 18px; height: 62px; border-bottom: 1px solid var(--line); color: var(--text-3); }
  .input input { flex: 1; height: 100%; border: 0; background: none; outline: none; font-size: 1.06rem; color: var(--text); }
  kbd { display: inline-grid; place-items: center; min-width: 22px; height: 22px; padding: 0 6px; border-radius: 6px; background: var(--surface-2); border: 1px solid var(--line); font-size: 0.72rem; color: var(--text-3); }
  ul { max-height: min(56vh, 460px); overflow-y: auto; padding: 8px; }
  .group { padding: 10px 12px 6px; font-size: 0.7rem; font-weight: 650; letter-spacing: 0.12em; text-transform: uppercase; color: var(--text-3); }
  li a { display: flex; align-items: center; gap: 13px; padding: 8px 12px; border-radius: 12px; color: var(--text-2); }
  li a > :global(svg:last-child) { opacity: 0; transform: translateX(-4px); transition: opacity var(--t-fast), transform var(--t) var(--ease-out); }
  [data-active="true"] a { background: var(--surface-3); color: var(--text); }
  [data-active="true"] a > :global(svg:last-child) { opacity: 0.7; transform: none; }
  .thumb { width: 34px; flex: none; }
  .thumb :global(.art) { border-radius: 6px; }
  .icon { display: grid; place-items: center; width: 34px; height: 34px; border-radius: 10px; background: var(--surface-2); flex: none; }
  .text { flex: 1; min-width: 0; display: grid; }
  .text strong { font-weight: 600; font-size: 0.94rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .text small { color: var(--text-3); font-size: 0.8rem; }
  /* Photos sit in rows of thumbnails, one option each; floats, so the markup's whitespace leaves no gaps. */
  li.photo { float: left; width: 12.5%; }
  li:not(.photo) { clear: both; }
  ul::after { content: ""; display: block; clear: both; }
  li.photo a { display: block; padding: 3px; border-radius: 12px; }
  li.photo img { display: block; width: 100%; aspect-ratio: 1; object-fit: cover; border-radius: 9px; background: var(--surface-2); }
  li.photo a > :global(svg:last-child) { display: none; }
  .face { display: grid; flex: none; }
  .icon.cover { overflow: hidden; }
  .icon.cover img { width: 100%; height: 100%; object-fit: cover; }
  @media (max-width: 600px) { li.photo { width: 25%; } }
  .none { padding: 14px 12px; color: var(--text-3); font-size: 0.9rem; }
  footer { display: flex; gap: 18px; padding: 10px 18px; border-top: 1px solid var(--line); font-size: 0.76rem; color: var(--text-3); }
  footer span { display: inline-flex; gap: 4px; align-items: center; }
  @media (max-width: 600px) { footer { display: none; } .palette { top: 10px; } }
</style>
