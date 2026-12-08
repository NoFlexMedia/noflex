<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { loadWatchlist, watchlist } from "$lib/requests.svelte.js";
  import CatalogState from "$components/CatalogState.svelte";
  import DiscoverGrid from "$components/discover/DiscoverGrid.svelte";
  import CatalogPage from "../CatalogPage.svelte";
  import CatalogSkeleton from "../CatalogSkeleton.svelte";

  let {}: RouteProps = $props();
  // Another device may have added to it since; read it fresh each visit.
  $effect(() => { void loadWatchlist(); });
</script>

<CatalogPage title="Watchlist">
  {#if watchlist.items.length}
    <DiscoverGrid id="watchlist-grid" items={watchlist.items} />
  {:else if watchlist.error}
    <CatalogState error title="Your watchlist didn’t load" detail={watchlist.error} action={() => void loadWatchlist()} />
  {:else if watchlist.loaded}
    <CatalogState icon="bookmark-simple" title="Nothing on your watchlist" detail="Hold OK on a title in Discover or search, or open its page, to keep it here for later." />
  {:else}
    <CatalogSkeleton />
  {/if}
</CatalogPage>
