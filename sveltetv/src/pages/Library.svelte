<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { LIBRARY_WORKS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import CatalogPage from "./CatalogPage.svelte";
  import AudiobookShelf from "./books/AudiobookShelf.svelte";

  let { params, location }: RouteProps = $props();
  const found = $derived(app.libraries.find((library) => library.id === params.id));
  const name = $derived(found?.name ?? "Library");
</script>

{#if found?.kind === "AUDIOBOOKS"}
  {#key location.key}
    <AudiobookShelf title={name} library={found.id} historyKey={location.key} />
  {/key}
{:else}
<CatalogPage title={name}>
  {#key location.key}
    {@const library = params.id}
    <BrowseGrid historyKey={location.key} loadPage={(after) => request(LIBRARY_WORKS, { library, after })}
      emptyTitle="This library is empty" emptyDetail="Run a scan from a browser once media is in place." errorTitle="This library is out of reach" />
  {/key}
</CatalogPage>
{/if}
