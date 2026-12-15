<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { RouteProps } from "svelte-tv-native/primitives/router";
  import { app } from "$lib/session.svelte.js";
  import WorkBrowser from "./WorkBrowser.svelte";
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
  {#key location.key}
    <WorkBrowser title={name} library={params.id} historyKey={location.key}
      emptyTitle="This library is empty" emptyDetail="Run a scan from a browser once media is in place." errorTitle="This library is out of reach" />
  {/key}
{/if}
