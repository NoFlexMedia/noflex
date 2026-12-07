<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "sveltetv/primitives/router";
  import { LIBRARY_WORKS } from "$lib/graphql/documents.js";
  import { request } from "$lib/graphql.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import BrowseGrid from "$components/BrowseGrid.svelte";
  import CatalogPage from "./CatalogPage.svelte";

  let { params, location }: RouteProps = $props();
  const name = $derived(app.libraries.find((library) => library.id === params.id)?.name ?? "Library");
</script>

<CatalogPage title={name}>
  {#key location.key}
    {@const library = params.id}
    <BrowseGrid historyKey={location.key} loadPage={(after) => request(LIBRARY_WORKS, { library, after })}
      emptyTitle="This library is empty" emptyDetail="Run a scan from a browser once media is in place." errorTitle="This library is out of reach" />
  {/key}
</CatalogPage>
