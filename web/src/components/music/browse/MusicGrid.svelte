<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import { inview } from "$lib/actions/index.js";
  import { failure, nextPage, refetch } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import MusicCard from "./MusicCard.svelte";
  import SquareSkeleton from "./SquareSkeleton.svelte";

  /**
   * A paginated store's albums or artists as a grid of square cards, read a
   * page further as the end comes near. `round` shapes the skeletons for artists.
   */
  let { works, round = false, emptyTitle, emptyMessage, noun = "titles" } = $props();

  let items = $derived($works.data?.works.edges.map((edge) => edge.node) ?? []);
  let loading = $derived($works.fetching);
  let error = $derived(failure($works));
  let more = $state(false);
  async function loadMore() {
    if (!$works.pageInfo.hasNextPage || more || loading) return;
    more = true;
    await attempt(() => nextPage(works));
    more = false;
  }
</script>

{#if error && !items.length}
  <State kind="error" title="Couldn’t open this page" message={error} action={() => refetch(works)} />
{:else if loading && !items.length}
  <div class="music-grid" aria-busy="true"><SquareSkeleton count={18} {round} /></div>
{:else if !items.length}
  <State icon={MusicNotes} title={emptyTitle} message={emptyMessage} />
{:else}
  <div class="music-grid stagger" class:refreshing={loading}>
    {#each items as work, index (work.id)}<div style:--i={index % 24}><MusicCard {work} key="grid:{work.id}" /></div>{/each}
  </div>
  {#if $works.pageInfo.hasNextPage}
    {#key items.length}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner"></span>{/if}</div>{/key}
  {:else if items.length > 24}
    <p class="end">That’s everything — {items.length} {noun}.</p>
  {/if}
{/if}

<style>
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
  .refreshing { opacity: 0.55; transition: opacity var(--t); }
  .sentinel { display: grid; place-items: center; height: 120px; }
  .end { text-align: center; color: var(--text-3); font-size: 0.86rem; padding: 40px 0 0; }
</style>
