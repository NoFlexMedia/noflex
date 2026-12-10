<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { graphql } from "$houdini";
  import { failure, fetchQuery } from "$lib/graphql.js";
  import { managed } from "$lib/workMenu.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import AdminSheet from "./AdminSheet.svelte";

  /**
   * The manage sheet for the title a menu's Edit details… names (`managed`),
   * mounted once by the layout: an album, artist or track has no detail page
   * of its own to hold one. Edits land in the cache, which the sheet reads.
   */
  const store = graphql(`
    query ManagedWork($id: ID!) { work(id: $id) { ...WorkFull } }
  `);
  let open = $state(false);
  let work = $derived(managed.id && $store.data?.work?.id === managed.id ? $store.data.work : null);
  $effect(() => {
    const id = managed.id;
    if (!id) return;
    fetchQuery(store, { id }).then(() => {
      if (managed.id !== id) return;
      if ($store.data?.work?.id === id) open = true;
      else {
        toast(failure($store) ? "Couldn’t open its details" : "That title isn’t here any more", "error");
        managed.id = null;
      }
    });
  });
  // Closing lets the next Edit details… ask afresh.
  $effect(() => { if (!open) managed.id = null; });
</script>

{#if work}<AdminSheet bind:open {work} onremoved={() => (open = false)} />{/if}
