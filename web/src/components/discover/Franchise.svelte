<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DiscoverRail from "./DiscoverRail.svelte";

  /** A film's collection, every part marked as in the library or not. */
  let { collection } = $props();
  let held = $derived(collection.parts.filter((part) => part.work).length);
</script>

{#if collection.parts.length > 1}
  <DiscoverRail title={collection.name} eyebrow={held === collection.parts.length ? "All in your library" : `${held} of ${collection.parts.length} in your library`} items={collection.parts} id="collection" />
{/if}
