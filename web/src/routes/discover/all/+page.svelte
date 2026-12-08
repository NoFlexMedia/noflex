<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import Compass from "phosphor-svelte/lib/Compass";
  import FunnelSimple from "phosphor-svelte/lib/FunnelSimple";
  import { untrack } from "svelte";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { DiscoverStore } from "$houdini";
  import { inview } from "$lib/actions/index.js";
  import { activeCount, choiceOf, emptyFilter, filterHref, filterInput, filterOfList, headingOf, isFiltered, LISTS, logoTile, parseFilter } from "$lib/discoverFilter.svelte.js";
  import { request } from "$lib/graphql.js";
  import { distinctTitles, itemKey } from "$lib/requests.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import DiscoverCard from "$components/discover/DiscoverCard.svelte";
  import FilterChips from "$components/discover/FilterChips.svelte";
  import FilterSheet from "$components/discover/FilterSheet.svelte";
  import Badge from "$components/ui/Badge.svelte";

  const TITLES = {
    TRENDING_TODAY: "Trending today",
    TRENDING_THIS_WEEK: "Trending this week",
    POPULAR: "Popular",
    UPCOMING: "Coming soon",
    NOW_SHOWING: { MOVIE: "In cinemas", SERIES: "On the air" },
    TOP_RATED: "Top rated",
  };
  let params = $derived(page.url.searchParams);
  let filtered = $derived(isFiltered(params));
  let kind = $derived(params.get("kind") === "SERIES" ? "SERIES" : "MOVIE");
  let list = $derived(filtered ? "FILTERED" : Object.hasOwn(TITLES, params.get("list") ?? "") ? params.get("list") : "TRENDING_THIS_WEEK");
  // A fixed list opens the sheet on the filter that shows the same titles.
  let filter = $derived(filtered ? parseFilter(params) : filterOfList(list, kind));
  // What the grid was asked for: a new one restarts it, a sheet tweak included.
  let asking = $derived(filtered ? filterHref(filter) : `${kind}:${list}`);
  let plural = $derived(kind === "SERIES" ? "series" : "films");

  /** The only condition, when there's one: a genre's, studio's, network's or service's own grid. */
  let only = $derived.by(() => {
    if (!filtered || activeCount(filter) !== 1) return null;
    const one = LISTS.find((entry) => filter[entry.key].length === 1);
    return one ? { ...one, id: filter[one.key][0] } : null;
  });
  let heading = $derived(filtered ? headingOf(filter) : typeof TITLES[list] === "string" ? TITLES[list] : TITLES[list][kind]);
  let onlyLogo = $derived(only && (only.key === "studios" || only.key === "networks") ? choiceOf(kind, only.facet, only.id) : null);

  // Pages are numbered, not cursors, and every page is a fresh ask of the provider.
  let items = $state.raw([]);
  let next = $state(1);
  let total = $state(1);
  let results = $state(null);
  let loading = $state(false);
  let error = $state("");
  let sheet = $state(false);

  $effect(() => {
    asking;
    untrack(() => {
      items = []; next = 1; total = 1; results = null; error = ""; loading = false;
      void more();
    });
  });

  async function more() {
    if (loading || next > total) return;
    loading = true;
    const asked = asking;
    const input = { ids: [], query: null, filter: filtered ? filterInput(filter) : null };
    try {
      const data = await request(new DiscoverStore(), { kind, list, input, page: next });
      if (asked !== asking) return;
      items = distinctTitles([...items, ...data.discover.items]);
      total = data.discover.totalPages;
      results = data.discover.totalResults ?? null;
      next = data.discover.page + 1;
    } catch (cause) {
      if (asked === asking) error = cause.message;
    } finally {
      if (asked === asking) loading = false;
    }
  }

  function change(nextFilter) {
    // Tweaks to a filter replace its history entry, so Back leaves the grid
    // rather than undoing them one by one; leaving a fixed list is a step.
    void goto(filterHref(nextFilter), { replaceState: filtered, keepFocus: true, noScroll: true });
  }

  let count = $derived(activeCount(filter));
  let summary = $derived(results == null ? `${kind === "SERIES" ? "Series" : "Films"}, in and out of your library.` : results === 0 ? `No ${plural} match.` : `${results.toLocaleString()} ${results === 1 ? plural.replace(/s$/, "") : plural}, in and out of your library.`);
</script>

<svelte:head><title>{heading} · Discover · NoFlex</title></svelte:head>

<div class="page">
  <header class="page-head">
    <div>
      <a class="back" href="/discover"><CaretLeft size={15} />Discover</a>
      {#if onlyLogo?.imageUrl}<span class="logo" data-tile={logoTile(onlyLogo.tone)}><img src={mediaUrl(onlyLogo.imageUrl)} alt="" /></span>{/if}
      <h1>{heading}</h1>
      <p>{summary}</p>
    </div>
    <div class="actions">
      <button class="btn" aria-haspopup="dialog" onclick={() => (sheet = true)}>
        <FunnelSimple size={16} />Filters{#if filtered && count}<Badge {count} label="{count} in use" />{/if}
      </button>
    </div>
  </header>

  {#if filtered}<FilterChips {filter} onchange={change} />{/if}

  {#if error && !items.length}
    <State kind="error" title="This list couldn’t load" message={error} action={more} />
  {:else if !items.length && (loading || next === 1)}
    <div class="poster-grid" aria-busy="true"><PosterSkeleton count={18} /></div>
  {:else if !items.length && filtered}
    <State icon={FunnelSimple} title="Nothing matches these filters" message="Loosen one, or start again from everything.">
      <button class="btn sm" onclick={() => (sheet = true)}>Change filters</button>
      {#if count}<a class="btn sm ghost" href={filterHref({ ...emptyFilter(kind), sort: filter.sort, ascending: filter.ascending })}>Clear filters</a>{/if}
    </State>
  {:else if !items.length}
    <State icon={Compass} title="Nothing here right now" message="The provider has nothing on this list. Try another from Discover." />
  {:else}
    <div class="poster-grid stagger">
      {#each items as item, index (itemKey(item))}<div style:--i={index % 20}><DiscoverCard {item} key="all:{itemKey(item)}" /></div>{/each}
    </div>
    {#if next <= total}
      {#key items.length}<div class="sentinel" use:inview={{ callback: more }}>{#if loading}<span class="spinner"></span>{:else if error}<button class="btn sm" onclick={more}>Try again</button>{/if}</div>{/key}
    {/if}
  {/if}
</div>

<FilterSheet bind:open={sheet} {filter} onchange={change} total={results} {loading} />

<style>
  .back { display: inline-flex; align-items: center; gap: 4px; margin-bottom: 8px; color: var(--text-3); font-size: 0.88rem; font-weight: 600; transition: color var(--t); }
  .back:hover { color: var(--text); }
  .logo { display: flex; width: fit-content; height: 60px; margin: 6px 0 12px; padding: 10px 16px; border: 1px solid var(--line); border-radius: var(--r-s); background: var(--surface); }
  .logo[data-tile="light"] { background: var(--logo-light); border-color: transparent; }
  .logo[data-tile="mid"] { background: var(--logo-mid); border-color: transparent; }
  .logo img { height: 100%; max-width: 180px; object-fit: contain; }
  .sentinel { display: grid; place-items: center; height: 120px; }
</style>
