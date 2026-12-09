<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MusicGrid from "$components/music/browse/MusicGrid.svelte";
  import SortBar from "$components/music/browse/SortBar.svelte";

  let { data: route } = $props();
  const SORTS = [{ value: "TITLE_ASC", label: "Name A–Z" }, { value: "TITLE_DESC", label: "Name Z–A" }, { value: "DATE_ADDED_DESC", label: "Recently added" }, { value: "RANDOM", label: "Shuffle" }];
</script>

<svelte:head><title>Artists · Music · NoFlex</title></svelte:head>

<SortBar sorts={SORTS} fallback="TITLE_ASC" />
<MusicGrid works={route.artists} round noun="artists" emptyTitle="No artists yet" emptyMessage="Artists show here once a music library has been scanned." />
