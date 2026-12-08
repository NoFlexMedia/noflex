<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { watchlist } from "$lib/requests.svelte.js";
  import DiscoverRail from "./DiscoverRail.svelte";

  /** The viewer's watchlist as a rail, newest first; nothing at all while it's empty. */
  let { title = "Your watchlist" } = $props();
  let items = $derived(watchlist.items.slice(0, 24).map(asItem));

  /** A watchlist entry as the cards take a discovered title. */
  function asItem(entry) {
    return { kind: entry.kind, title: entry.title, year: entry.year, externalIds: entry.externalIds, posterUrl: entry.posterUrl, work: entry.work, onWatchlist: true, request: entry.request ?? null };
  }
</script>

{#if items.length}<DiscoverRail {title} {items} href="/watchlist" />{/if}
