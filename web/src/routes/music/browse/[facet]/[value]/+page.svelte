<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import Radio from "phosphor-svelte/lib/Radio";
  import { page } from "$app/state";
  import { MusicBrowseChoicesStore } from "$houdini";
  import { fetchQuery } from "$lib/graphql.js";
  import { music, startRadio } from "$lib/music/player.svelte.js";
  import { browseFacet, browseRadio, browseValues } from "$music/browse";
  import MusicGrid from "$components/music/browse/MusicGrid.svelte";
  import SortBar from "$components/music/browse/SortBar.svelte";

  /** One genre's, mood's, style's, decade's or label's albums, and its radio (DESIGN.md Music). */
  let { data: route } = $props();
  const SORTS = [{ value: "TITLE_ASC", label: "Title A–Z" }, { value: "YEAR_DESC", label: "Newest release" }, { value: "YEAR_ASC", label: "Oldest release" }, { value: "DATE_ADDED_DESC", label: "Recently added" }, { value: "RANDOM", label: "Shuffle" }];

  let key = $derived(page.params.facet);
  let value = $derived(page.params.value);
  let facet = $derived(browseFacet(key));

  // The name as the library writes it, from the same list Browse shows (kept for the session).
  const choices = new MusicBrowseChoicesStore();
  $effect(() => { fetchQuery(choices); });
  let found = $derived(browseValues($choices.data?.workFacets ?? [], key).find((each) => each.value === value));
  let name = $derived(found?.label ?? (key === "decade" ? `${Number.parseInt(value, 10)}s` : value));
  let radio = $derived(browseRadio(key, value));
  let busy = $derived(music.preparing === `browse:${key}:${value}`);
</script>

<svelte:head><title>{name} · Music · NoFlex</title></svelte:head>

<header class="head">
  <a class="back" href="/music/browse"><ArrowLeft size={16} />Browse</a>
  <p class="eyebrow">{facet?.one}</p>
  <h2>{name}</h2>
  {#if found}<p class="facts">{found.count} {found.count === 1 ? "album" : "albums"}</p>{/if}
</header>

<SortBar sorts={SORTS} fallback="TITLE_ASC">
  <button class="btn primary" disabled={busy} onclick={() => startRadio(radio, { key: `browse:${key}:${value}` })}>{#if busy}<span class="spinner sm"></span>{:else}<Radio size={18} />{/if}{name} radio</button>
</SortBar>
<MusicGrid works={route.albums} noun="albums" emptyTitle="No albums here" emptyMessage="Nothing in the library carries this any more." />

<style>
  .head { display: grid; justify-items: start; gap: 4px; margin-bottom: 18px; }
  .back { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: 0.86rem; font-weight: 600; margin-bottom: 6px; }
  .back:hover { color: var(--text); }
  h2 { font-size: clamp(1.6rem, 3vw, 2.3rem); letter-spacing: -0.03em; line-height: 1.1; overflow-wrap: anywhere; }
  .facts { color: var(--text-2); font-size: 0.92rem; }
</style>
