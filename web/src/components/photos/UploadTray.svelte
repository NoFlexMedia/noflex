<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import CloudArrowUp from "phosphor-svelte/lib/CloudArrowUp";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import X from "phosphor-svelte/lib/X";
  import { bytes } from "$lib/format.js";
  import { uploads } from "$lib/photos/upload.svelte.js";

  let expanded = $state(false);
  let summary = $derived(uploads.summary);
  let busy = $derived(uploads.busy);
  let failures = $derived(uploads.items.filter((item) => item.status === "failed"));
  // In the library, but not in the album they were sent into.
  let notAdded = $derived(uploads.items.filter((item) => item.albumError));
  let problems = $derived([...failures.map((item) => ({ item, error: item.error })), ...notAdded.map((item) => ({ item, error: `In your library, not the album: ${item.albumError}` }))]);
  let progress = $derived(summary.bytes ? summary.sentBytes / summary.bytes : busy ? 0 : 1);
  let hashing = $derived(uploads.items.filter((item) => item.status === "hashing").length);

  let title = $derived.by(() => {
    if (uploads.halted) return "Uploads paused";
    if (busy && hashing && !summary.sentBytes) return `Preparing ${hashing} ${hashing === 1 ? "file" : "files"}…`;
    if (busy) return `Uploading · ${summary.done + summary.skipped + failures.length} of ${summary.total} done`;
    if (failures.length) return `${failures.length} couldn’t be uploaded`;
    if (notAdded.length) return `${notAdded.length} couldn’t be added to the album`;
    return summary.done ? `${summary.done} uploaded` : "Nothing new to upload";
  });
  let detail = $derived.by(() => {
    const parts = [];
    if (uploads.halted) parts.push(uploads.halted);
    else if (summary.bytes) parts.push(`${bytes(summary.sentBytes)} of ${bytes(summary.bytes)}`);
    if (summary.restored) parts.push(`${summary.restored} ${summary.restored === 1 ? "original" : "originals"} brought back`);
    if (summary.skipped) parts.push(`${summary.skipped} already in your library`);
    if (notAdded.length && failures.length) parts.push(`${notAdded.length} not added to the album`);
    return parts.join(" · ");
  });
</script>

{#if uploads.items.length}
  <section class="tray" aria-live="polite" aria-label="Uploads">
    <div class="head">
      <span class="glyph" class:warn={uploads.halted || (!busy && problems.length)} class:done={!busy && !problems.length}>
        {#if busy && !uploads.halted}<CloudArrowUp size={18} />{:else if uploads.halted || problems.length}<WarningCircle size={18} />{:else}<CheckCircle size={18} weight="fill" />{/if}
      </span>
      <div class="what"><strong>{title}</strong>{#if detail}<small>{detail}</small>{/if}</div>
      {#if problems.length}<button class="icon-btn sm" type="button" aria-label={expanded ? "Hide problems" : "Show problems"} aria-expanded={expanded} onclick={() => (expanded = !expanded)}><CaretDown size={16} /></button>{/if}
      {#if busy}
        <button class="btn ghost sm" type="button" onclick={() => uploads.cancel()}>Cancel</button>
      {:else}
        <button class="icon-btn sm" type="button" aria-label="Dismiss" onclick={() => uploads.clear()}><X size={16} /></button>
      {/if}
    </div>
    <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(progress * 100)}><span style:width="{progress * 100}%"></span></div>
    {#if uploads.halted || (!busy && problems.length)}
      <div class="row actions"><button class="btn sm" type="button" onclick={() => uploads.retry()}>Try again</button></div>
    {/if}
    {#if expanded && problems.length}
      <ul class="failures">
        {#each problems as { item, error } (item.id)}<li><span>{item.file.name}</span><small>{error}</small></li>{/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .tray { position: fixed; z-index: 45; right: 20px; bottom: 20px; width: min(380px, calc(100vw - 24px)); padding: 14px; border-radius: var(--r-l); background: var(--bg-raised); border: 1px solid var(--line-strong); box-shadow: var(--shadow-3); display: grid; gap: 10px; animation: tray-in 320ms var(--ease-spring); }
  @keyframes tray-in { from { transform: translateY(16px); opacity: 0; } }
  .head { display: flex; align-items: center; gap: 10px; }
  .glyph { display: grid; place-items: center; width: 34px; height: 34px; border-radius: 11px; background: var(--surface-2); color: var(--text-2); flex: none; }
  .glyph.done { color: var(--success); }
  .glyph.warn { color: var(--warning); }
  .what { flex: 1; display: grid; min-width: 0; }
  .what strong { font-size: 0.9rem; font-weight: 600; }
  .what small { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar { height: 4px; border-radius: 4px; background: var(--surface-2); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--accent); border-radius: inherit; transition: width 300ms var(--ease-out); }
  .actions { justify-content: flex-end; }
  .failures { list-style: none; margin: 0; padding: 0; max-height: 200px; overflow-y: auto; display: grid; gap: 8px; }
  .failures li { display: grid; font-size: 0.84rem; }
  .failures span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .failures small { color: var(--text-3); }
  @media (max-width: 759px) { .tray { right: 12px; bottom: calc(76px + env(safe-area-inset-bottom)); } }
</style>
