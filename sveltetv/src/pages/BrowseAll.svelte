<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { categoryBySlug } from "$lib/categories.js";
  import CatalogState from "$components/CatalogState.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import WorkBrowser from "./WorkBrowser.svelte";

  let { params, location }: RouteProps = $props();
  const category = $derived(categoryBySlug(params.category ?? ""));
</script>

{#if category}
  {@const known = category}
  {#key location.key}
    <WorkBrowser title={`All ${known.label}`} category={known.value} historyKey={location.key}
      emptyTitle={`No ${known.label.toLowerCase()} yet`} emptyDetail="Nothing here so far." errorTitle={`${known.label} is out of reach`} />
  {/key}
{:else}
  <CatalogPage title="Browse">
    <CatalogState error title="There’s nothing here" detail="This category doesn’t exist on this server." />
  </CatalogPage>
{/if}
