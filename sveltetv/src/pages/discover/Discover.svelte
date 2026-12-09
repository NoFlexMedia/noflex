<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import { useNavigate, type RouteProps } from "svelte-tv-native/primitives/router";
  import { facetPath, listPath, type Kind } from "$lib/discoverFilter.js";
  import { DISCOVER_BROWSE_BY, DISCOVER_HOME } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { discovery, ensureWatchlist, watchlist } from "$lib/requests.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import Button from "$components/Button.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import ChoiceRail from "$components/discover/ChoiceRail.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  let {}: RouteProps = $props();
  const navigate = useNavigate();
  const home = createQuery(DISCOVER_HOME, () => (discovery.enabled ? {} as never : null));
  const ways = createQuery(DISCOVER_BROWSE_BY, () => (discovery.enabled ? {} as never : null));
  const data = $derived(home.data());
  $effect(() => { if (discovery.enabled) ensureWatchlist(); });

  type Field = "movies" | "series" | "popularMovies" | "popularSeries" | "upcoming" | "airing";
  type Facet = "movieGenres" | "seriesGenres" | "studios" | "networks" | "services";
  // Lists of titles, with the ways in between them, in the web's order.
  const RAILS: ({ field: Field; title: string; kind: Kind; list: string } | { choices: Facet; title: string; kind: Kind; key: "genres" | "studios" | "networks" | "services"; variant?: "icon" | "logo" })[] = [
    { field: "movies", title: "Trending films", kind: "MOVIE", list: "TRENDING_THIS_WEEK" },
    { field: "series", title: "Trending series", kind: "SERIES", list: "TRENDING_THIS_WEEK" },
    { choices: "movieGenres", title: "Film genres", kind: "MOVIE", key: "genres" },
    { field: "upcoming", title: "Coming soon", kind: "MOVIE", list: "UPCOMING" },
    { field: "airing", title: "On the air", kind: "SERIES", list: "NOW_SHOWING" },
    { choices: "services", title: "Streaming services", kind: "MOVIE", key: "services", variant: "icon" },
    { choices: "seriesGenres", title: "Series genres", kind: "SERIES", key: "genres" },
    { field: "popularMovies", title: "Popular films", kind: "MOVIE", list: "POPULAR" },
    { choices: "studios", title: "Studios", kind: "MOVIE", key: "studios", variant: "logo" },
    { field: "popularSeries", title: "Popular series", kind: "SERIES", list: "POPULAR" },
    { choices: "networks", title: "Networks", kind: "SERIES", key: "networks", variant: "logo" },
  ];
  const requests = $derived(discovery.canRequestMovies || discovery.canRequestSeries);
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
  {#if discovery.loaded && !discovery.enabled}
    <CatalogState y={380} icon="compass" title="Discover is off"
      detail={app.viewer?.isAdmin ? "Turn it on in Administration → Requests, in a browser. While it’s on, what viewers browse here is sent to the discovery provider." : "An administrator hasn’t turned it on for you."} />
  {:else if !data && home.error()}
    <CatalogState y={380} error title="Discover couldn’t load" detail={home.error()} action={home.refetch} />
  {:else if !data}
    <SkeletonPulse>
      <view y={64} width={420} height={72} color={color.surface2} />
      <CatalogSkeleton y={330} rows={1} columns={7} pulse={false} />
    </SkeletonPulse>
  {:else}
    <Column id="discover-rails" width={PAGE_WIDTH} height={SCREEN.height * 3} scroll="always" gap={8}>
      <view width={PAGE_WIDTH} height={300} forwardFocus={0}>
        <text y={48} fontSize={type.caption} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>BEYOND YOUR LIBRARY</text>
        <text y={84} fontSize={type.heading} fontWeight={weight.bold}>Discover</text>
        <text y={158} width={1300} contain="width" maxLines={1} fontSize={type.body} color={color.text2}>{requests ? "What’s new and popular, whether or not it’s here yet. Ask for what you’d like to watch." : "What’s new and popular, whether or not it’s here yet."}</text>
        <!-- Something to focus above the rails keeps the heading on screen as the page opens. -->
        <Row y={214} width={PAGE_WIDTH} height={68} gap={18} scroll="none">
          {#if requests}
            <Button id="discover-requests" label="My requests" icon="tray" onPress={() => navigate("/requests")} />
          {/if}
          <Button id="discover-watchlist" label="Watchlist" icon="bookmark-simple" onPress={() => navigate("/watchlist")} />
        </Row>
      </view>
      {#if watchlist.items.length}
        <DiscoverRail id="discover-watchlist-rail" title="Your watchlist" items={watchlist.items} onMore={() => navigate("/watchlist")} />
      {/if}
      {#each RAILS as rail (rail.title)}
        {#if "field" in rail}
          {@const known = rail}
          <DiscoverRail id={`discover-${rail.field}`} title={rail.title} items={data[rail.field].items} onMore={() => navigate(listPath(known.kind, known.list))} />
        {:else if ways.data()?.[rail.choices]?.length}
          {@const known = rail}
          <ChoiceRail id={`discover-${rail.choices}`} title={rail.title} variant={rail.variant} choices={ways.data()![rail.choices].slice(0, 30)}
            onPick={(choice) => navigate(facetPath(known.kind, known.key, choice.value))} />
        {/if}
      {/each}
    </Column>
  {/if}
</view>
