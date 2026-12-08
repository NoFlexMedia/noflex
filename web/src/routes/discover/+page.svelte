<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Compass from "phosphor-svelte/lib/Compass";
  import Tray from "phosphor-svelte/lib/Tray";
  import { DiscoverBrowseByStore } from "$houdini";
  import { asChoices, facetHref, learn, regionName } from "$lib/discoverFilter.svelte.js";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { discovery, ensureWatchlist, watchlist } from "$lib/requests.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import RailSkeleton from "$components/RailSkeleton.svelte";
  import State from "$components/State.svelte";
  import ChoiceRail from "$components/discover/ChoiceRail.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import WatchlistRail from "$components/discover/WatchlistRail.svelte";

  let { data: route } = $props();
  let home = $derived(route.home);
  let data = $derived($home.data);
  $effect(() => { ensureWatchlist(); });

  // Lists of titles, with the ways in (genres, services, studios, networks) between them.
  const RAILS = [
    { field: "movies", title: "Trending films", eyebrow: "This week", kind: "MOVIE", list: "TRENDING_THIS_WEEK" },
    { field: "series", title: "Trending series", eyebrow: "This week", kind: "SERIES", list: "TRENDING_THIS_WEEK" },
    { choices: "movieGenres", title: "Film genres", kind: "MOVIE", key: "genres", facet: "GENRE", variant: "genre" },
    { field: "upcoming", title: "Coming soon", kind: "MOVIE", list: "UPCOMING" },
    { field: "airing", title: "On the air", kind: "SERIES", list: "NOW_SHOWING" },
    { choices: "services", title: "Streaming services", kind: "MOVIE", key: "services", facet: "STREAMING_SERVICE", variant: "icon" },
    { choices: "seriesGenres", title: "Series genres", kind: "SERIES", key: "genres", facet: "GENRE", variant: "genre" },
    { field: "popularMovies", title: "Popular films", kind: "MOVIE", list: "POPULAR" },
    { choices: "studios", title: "Studios", kind: "MOVIE", key: "studios", facet: "STUDIO", variant: "logo" },
    { field: "popularSeries", title: "Popular series", kind: "SERIES", list: "POPULAR" },
    { choices: "networks", title: "Networks", kind: "SERIES", key: "networks", facet: "NETWORK", variant: "logo" },
  ];
  const allHref = (rail) => `/discover/all?kind=${rail.kind}&list=${rail.list}`;

  // The ways in come after the titles, so a slow genre list never holds them up.
  let ways = $state(null);
  $effect(() => {
    if (!discovery.enabled) return;
    request(new DiscoverBrowseByStore()).then((data) => {
      const read = {};
      for (const rail of RAILS) {
        if (!rail.choices) continue;
        read[rail.choices] = asChoices(data[rail.choices]);
        learn(rail.kind, rail.facet, read[rail.choices]);
      }
      ways = read;
    }, () => { ways = {}; });
  });
</script>

<svelte:head><title>Discover · NoFlex</title></svelte:head>

<div class="page full-bleed">
  <header class="page-head">
    <div>
      <p class="eyebrow">Beyond your library</p>
      <h1>Discover</h1>
      <p>What’s new and popular, whether or not it’s here yet.{#if discovery.canRequestMovies || discovery.canRequestSeries} Ask for what you’d like to watch.{/if}</p>
    </div>
    {#if discovery.canRequestMovies || discovery.canRequestSeries}
      <div class="actions"><a class="btn" href="/account?tab=requests"><Tray size={16} />My requests</a></div>
    {/if}
  </header>

  {#if discovery.loaded && !discovery.enabled}
    <State icon={Compass} title="Discover is off" message={app.viewer.isAdmin ? "Turn it on in Administration → Requests. While it’s on, what viewers browse here is sent to the discovery provider." : "An administrator hasn’t turned it on for you."}>
      {#if app.viewer.isAdmin}<a class="btn sm" href="/admin?tab=requests">Open request settings</a>{/if}
    </State>
  {:else if $home.fetching && !data}
    <div aria-busy="true">{#each [0, 1, 2] as _}<div class="gap"><RailSkeleton /></div>{/each}</div>
  {:else if failure($home) && !data}
    <State kind="error" title="Discover couldn’t load" message={failure($home)} action={() => refetch(home)} />
  {:else if data}
    {#if watchlist.items.length}<WatchlistRail />{/if}
    {#each RAILS as rail (rail.field ?? rail.choices)}
      {#if rail.choices}
        {#if !ways || ways[rail.choices]?.length}
          <ChoiceRail title={rail.title} eyebrow={rail.facet === "STREAMING_SERVICE" ? regionName(discovery.region) : null} variant={rail.variant} items={ways?.[rail.choices]?.slice(0, rail.variant === "icon" ? 24 : 40) ?? []} loading={!ways} hrefOf={(item) => facetHref(rail.kind, rail.key, item.id)} />
        {/if}
      {:else if data[rail.field]?.items.length}<DiscoverRail title={rail.title} eyebrow={rail.eyebrow ?? null} items={data[rail.field].items} href={allHref(rail)} />{/if}
    {/each}
  {/if}
</div>

<style>
  .gap { margin-top: 38px; }
  .page-head { margin-bottom: 0; }
</style>
