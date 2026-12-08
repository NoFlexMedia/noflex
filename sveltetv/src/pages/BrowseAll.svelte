<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { categoryBySlug } from "$lib/categories.js";
  import { CATEGORY_WORKS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import CatalogState from "$components/CatalogState.svelte";
  import CatalogPage from "./CatalogPage.svelte";

  let { params, location }: RouteProps = $props();
  const category = $derived(categoryBySlug(params.category ?? ""));
</script>

<CatalogPage title={category ? `All ${category.label}` : "Browse"}>
  {#if category}
    {@const known = category}
    {#key location.key}
      <BrowseGrid historyKey={location.key} loadPage={(after) => request(CATEGORY_WORKS, { category: known.value, after })}
        emptyTitle={`No ${known.label.toLowerCase()} yet`} emptyDetail="Nothing here so far." errorTitle={`${known.label} is out of reach`} />
    {/key}
  {:else}
    <CatalogState error title="There’s nothing here" detail="This category doesn’t exist on this server." />
  {/if}
</CatalogPage>
