<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import { inview } from "$lib/actions/index.js";
  import { failure, nextPage, refetch } from "$lib/graphql.js";
  import { playMusic, startRadio } from "$lib/music/player.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import SortBar from "$components/music/browse/SortBar.svelte";
  import TrackList from "$components/music/browse/TrackList.svelte";

  let { data: route } = $props();
  let works = $derived(route.tracks);
  const SORTS = [{ value: "TITLE_ASC", label: "Title A–Z" }, { value: "TITLE_DESC", label: "Title Z–A" }, { value: "DATE_ADDED_DESC", label: "Recently added" }, { value: "YEAR_DESC", label: "Newest release" }, { value: "RANDOM", label: "Shuffle" }];

  let items = $derived($works.data?.works.edges.map((edge) => edge.node) ?? []);
  let loading = $derived($works.fetching);
  let more = $state(false);
  async function loadMore() {
    if (!$works.pageInfo.hasNextPage || more || loading) return;
    more = true;
    await attempt(() => nextPage(works));
    more = false;
  }
  // A row plays the list as it's loaded, from that row on.
  const play = (track) => playMusic({ works: items.map((item) => item.id) }, { startWorkId: track.id });
</script>

<svelte:head><title>Tracks · Music · NoFlex</title></svelte:head>

<SortBar sorts={SORTS} fallback="TITLE_ASC">
  <!-- Every track at random is the library's own station, which never runs out. -->
  <button class="btn sm" onclick={() => startRadio({ kind: "LIBRARY" })}><Shuffle size={16} />Shuffle the library</button>
</SortBar>

{#if failure($works) && !items.length}
  <State kind="error" title="Couldn’t open this page" message={failure($works)} action={() => refetch(works)} />
{:else if loading && !items.length}
  <div class="rows" aria-busy="true">{#each Array(12) as _}<div class="skeleton row"></div>{/each}</div>
{:else if !items.length}
  <State icon={MusicNotes} title="No tracks yet" message="Tracks show here once a music library has been scanned." />
{:else}
  <div class:refreshing={loading}><TrackList tracks={items} onplay={play} art label="Tracks" /></div>
  {#if $works.pageInfo.hasNextPage}
    {#key items.length}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner"></span>{/if}</div>{/key}
  {/if}
{/if}

<style>
  .rows { display: grid; gap: 8px; }
  .row { height: 52px; border-radius: var(--r-s); }
  .refreshing { opacity: 0.55; transition: opacity var(--t); }
  .sentinel { display: grid; place-items: center; height: 120px; }
</style>
