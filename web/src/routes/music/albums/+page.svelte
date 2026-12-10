<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import MusicGrid from "$components/music/browse/MusicGrid.svelte";
  import SortBar from "$components/music/browse/SortBar.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import { RELEASE_TYPES } from "$music/browse";

  let { data: route } = $props();
  const SORTS = [{ value: "DATE_ADDED_DESC", label: "Recently added" }, { value: "TITLE_ASC", label: "Title A–Z" }, { value: "YEAR_DESC", label: "Newest release" }, { value: "YEAR_ASC", label: "Oldest release" }, { value: "RANDOM", label: "Shuffle" }];
  let type = $derived(page.url.searchParams.get("type") ?? "");
  function setType(value) {
    const next = new URLSearchParams(page.url.searchParams);
    if (value) next.set("type", value); else next.delete("type");
    goto(`?${next}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
</script>

<svelte:head><title>Albums · Music · NoFlex</title></svelte:head>

<SortBar sorts={SORTS} fallback="DATE_ADDED_DESC">
  <div class="types"><Segmented value={type} items={RELEASE_TYPES} label="Release type" size="sm" onchange={setType} /></div>
</SortBar>
<MusicGrid works={route.albums} noun="albums" emptyTitle={type ? "None of these yet" : "No albums yet"} emptyMessage={type ? "Try another release type." : "Albums show here once a music library has been scanned."} />

<style>
  .types { max-width: 100%; overflow-x: auto; scrollbar-width: none; }
</style>
