<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Keeping an album, an artist or a playlist on this device: Download, its
     progress while it comes, and Downloaded once it's here (pressing it then
     offers to remove it). Failed tracks can be tried again. -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import { canKeep, keptLine, keptState, removeKept, toggleKeepPlaylist, toggleKeepWork } from "$lib/music/offline/actions.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";

  /** `work` (a track, album or artist) or `playlist`. */
  let { work = null, playlist = null } = $props();

  let id = $derived(work?.id ?? playlist?.id);
  let state = $derived(keptState(id));
  let source = $derived(offline.sourceFor(id));
  let line = $derived(keptLine(state));
  let shown = $derived(state.kind !== "none" || canKeep());

  function press() {
    if (playlist) void toggleKeepPlaylist(playlist);
    else void toggleKeepWork(work);
  }
</script>

{#if shown}
  {#if state.kind === "none"}
    <button class="btn lg" disabled={!canKeep()} onclick={press}><DownloadSimple size={19} />Download</button>
  {:else if state.kind === "reading"}
    <button class="btn lg" disabled><span class="spinner sm"></span>Download</button>
  {:else if state.kind === "fetching"}
    <button class="btn lg" title={line} onclick={() => removeKept(source)} aria-label="Downloading, {line}. Remove">
      <span class="ring" style:--p={state.total ? state.done / state.total : 0}></span><span class="tabular">{state.done}/{state.total}</span>
    </button>
  {:else}
    <button class="btn lg kept" title="{line}. Remove from this device" onclick={() => removeKept(source)}><CheckCircle size={19} weight="fill" />Downloaded</button>
    {#if state.failed && canKeep()}<button class="icon-btn" aria-label="Try the failed tracks again" title={line} onclick={() => offline.retry(source)}><ArrowClockwise size={19} /></button>{/if}
  {/if}
{/if}

<style>
  .kept :global(svg) { color: var(--accent); }
  .ring { width: 17px; height: 17px; border-radius: 50%; background: conic-gradient(var(--accent) calc(var(--p) * 360deg), var(--surface-3) 0); mask: radial-gradient(circle, transparent 5px, #000 5.5px); }
</style>
