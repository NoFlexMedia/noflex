<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import BookmarkSimple from "phosphor-svelte/lib/BookmarkSimple";
  import { discovery, ensureWatchlist, loadWatchlist, watchlist } from "$lib/requests.svelte.js";
  import Segmented from "$components/ui/Segmented.svelte";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import DiscoverCard from "$components/discover/DiscoverCard.svelte";

  $effect(() => { ensureWatchlist(); });
  let show = $state("all");
  let entries = $derived(watchlist.items.filter((entry) => show === "all" || (show === "here") === !!entry.work));
  const asItem = (entry) => ({ kind: entry.kind, title: entry.title, year: entry.year, externalIds: entry.externalIds, posterUrl: entry.posterUrl, work: entry.work, onWatchlist: true, request: entry.request ?? null });
  let here = $derived(watchlist.items.filter((entry) => entry.work).length);
</script>

<svelte:head><title>Watchlist · NoFlex</title></svelte:head>

<div class="page">
  <header class="page-head">
    <div>
      <p class="eyebrow">Yours</p>
      <h1>Watchlist</h1>
      <p>Films and series you mean to watch{discovery.enabled ? ", whether they’re here yet or not" : ""}.</p>
    </div>
    {#if watchlist.items.length && here && here < watchlist.items.length}
      <div class="actions"><Segmented bind:value={show} label="Show" items={[{ value: "all", label: "All" }, { value: "here", label: `Ready to watch · ${here}` }, { value: "away", label: "Not here yet" }]} /></div>
    {/if}
  </header>

  {#if watchlist.error && !watchlist.loaded}
    <State kind="error" title="Your watchlist didn’t load" message={watchlist.error} action={loadWatchlist} />
  {:else if !watchlist.loaded}
    <div class="poster-grid" aria-busy="true"><PosterSkeleton count={12} /></div>
  {:else if !watchlist.items.length}
    <State icon={BookmarkSimple} title="Nothing on your watchlist" message="Add a film or series from its page or its card’s menu, and it waits for you here.">
      {#if discovery.enabled}<a class="btn sm" href="/discover">Find something in Discover</a>{/if}
    </State>
  {:else}
    <div class="poster-grid stagger">
      {#each entries as entry, index (entry.key)}<div style:--i={index}><DiscoverCard item={asItem(entry)} key="watchlist:{entry.key}" /></div>{/each}
    </div>
  {/if}
</div>
