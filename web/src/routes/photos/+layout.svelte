<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { afterNavigate, goto } from "$app/navigation";
  import { page } from "$app/state";
  import { MediaQuery } from "svelte/reactivity";
  import { COLLECTIONS, TIMELINE, track } from "$lib/photos/nav.js";
  import CardMenu from "$components/photos/CardMenu.svelte";
  import DownloadStep from "$components/photos/DownloadStep.svelte";
  import UploadTray from "$components/photos/UploadTray.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  let { children } = $props();

  afterNavigate(track);

  // A phone has no sidebar: Photos' two roots are a switch at its top, as in the app.
  const phone = new MediaQuery("max-width: 759px");
  const SWITCH = [{ value: TIMELINE.href, label: "Photos" }, { value: COLLECTIONS.href, label: "Collections" }];
  let root = $derived(SWITCH.find((item) => item.value === page.url.pathname)?.value ?? null);
</script>

{#if phone.current && root}
  <div class="roots"><Segmented value={root} items={SWITCH} label="Photos or collections" onchange={(href) => goto(href)} /></div>
{/if}
{@render children()}
<UploadTray />
<DownloadStep />
<CardMenu />

<style>
  .roots { display: flex; justify-content: center; padding: calc(var(--topbar-h) + 8px) var(--gutter) 0; }
  .roots ~ :global(.page) { padding-top: 18px; }
</style>
