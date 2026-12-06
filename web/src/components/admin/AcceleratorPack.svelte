<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import StopCircle from "phosphor-svelte/lib/StopCircle";
  import Trash from "phosphor-svelte/lib/Trash";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import { ratio } from "./status/fmt.js";
  import Meter from "./status/Meter.svelte";

  /**
   * One accelerator pack's card. `downloadable` is `packsDownloadable`;
   * `reload` refetches `inference`, whose poll follows an install.
   */
  let { pack, downloadable, reload } = $props();

  const install = graphql(`
    mutation InstallAcceleratorPack($id: String!) {
      installAcceleratorPack(id: $id) { id state bytesDone bytesTotal error }
    }
  `);
  const cancelInstall = graphql(`
    mutation CancelAcceleratorPackInstall($id: String!) { cancelAcceleratorPackInstall(id: $id) }
  `);
  const remove = graphql(`
    mutation RemoveAcceleratorPack($id: String!) {
      removeAcceleratorPack(id: $id) { id state source removable }
    }
  `);

  let busy = $state(false);
  let termsOpen = $state(false);

  const SOURCE = { BUNDLED: "Built in", SYSTEM: "Provided by the system" };
  let canInstall = $derived(downloadable && (pack.state === "NOT_INSTALLED" || pack.state === "FAILED"));
  let status = $derived.by(() => {
    switch (pack.state) {
      case "LOADED": return { tone: "ok", label: pack.devices != null ? `Loaded · ${pack.devices} ${pack.devices === 1 ? "device" : "devices"}` : "Loaded" };
      case "INSTALLED": return { tone: "", label: "Installed" };
      default: return null;
    }
  });

  async function run(task, success) {
    busy = true;
    const done = await attempt(task, success);
    busy = false;
    if (done) await reload();
  }

  function start() {
    if (pack.terms) termsOpen = true;
    else run(() => install.mutate({ id: pack.id }), `Downloading ${pack.name}`);
  }

  function accept() {
    termsOpen = false;
    run(() => install.mutate({ id: pack.id }), `Downloading ${pack.name}`);
  }

  async function uninstall() {
    const confirmed = await confirmAction({
      title: `Remove ${pack.name}?`,
      message: "Nothing runs on it from now on, and its files are deleted. Its library stays in memory until the server restarts.",
      confirmLabel: "Remove",
      danger: true,
    });
    if (confirmed) run(() => remove.mutate({ id: pack.id }), `Removed ${pack.name}`);
  }
</script>

<li class="pack" class:active={pack.state === "DOWNLOADING" || pack.state === "UNPACKING"}>
  <div class="head">
    <strong>{pack.name}</strong>
    {#if pack.recommended}<span class="state accent">Recommended for your hardware</span>{/if}
  </div>
  <p class="summary">{pack.summary}</p>
  <div class="meta">
    {#each pack.vendors as vendor (vendor)}<span class="chip">{vendor}</span>{/each}
    <span class="small faint tabular">{bytes(pack.downloadBytes)} download</span>
  </div>

  {#if pack.state === "DOWNLOADING"}
    <div class="progress" aria-live="polite">
      <Meter pct={ratio(pack.bytesDone, pack.bytesTotal)} warn={101} bad={101} label="Download progress" />
      <div class="progress-foot">
        <span class="small faint tabular">{pack.bytesTotal ? `${bytes(pack.bytesDone)} of ${bytes(pack.bytesTotal)}` : "Starting…"}</span>
        <button class="btn sm ghost" disabled={busy} onclick={() => run(() => cancelInstall.mutate({ id: pack.id }), "Download cancelled")}>
          {#if busy}<span class="spinner sm"></span>{:else}<StopCircle size={14} />{/if}Cancel
        </button>
      </div>
    </div>
  {:else if pack.state === "UNPACKING"}
    <p class="unpacking" aria-live="polite"><span class="spinner sm"></span>Unpacking…</p>
  {/if}

  {#if status || SOURCE[pack.source]}
    <div class="status">
      {#if SOURCE[pack.source]}<span class="state">{SOURCE[pack.source]}</span>{/if}
      {#if status}<span class="state {status.tone}">{status.label}</span>{/if}
    </div>
  {/if}
  {#if pack.state === "LOAD_FAILED"}
    <p class="warn-note"><WarningCircle size={14} /><span>Couldn’t load: {pack.error ?? "no reason given"}</span></p>
  {:else if pack.state === "FAILED"}
    <p class="error"><WarningCircle size={14} /><span>Couldn’t install: {pack.error ?? "the download failed"}</span></p>
  {/if}

  {#if canInstall || pack.removable}
    <div class="actions">
      {#if canInstall}
        <button class="btn sm {pack.recommended ? 'primary' : ''}" disabled={busy} onclick={start}>
          {#if busy}<span class="spinner sm"></span>{:else if pack.state === "FAILED"}<ArrowCounterClockwise size={14} />{:else}<DownloadSimple size={14} />{/if}{pack.state === "FAILED" ? "Retry" : "Install"}
        </button>
      {/if}
      {#if pack.removable}
        <button class="btn sm ghost" disabled={busy} onclick={uninstall}>{#if busy}<span class="spinner sm"></span>{:else}<Trash size={14} />{/if}Remove</button>
      {/if}
    </div>
  {/if}
</li>

<Dialog bind:open={termsOpen} title="Install {pack.name}?" width={460}>
  <p class="terms">Downloads {pack.name} ({bytes(pack.downloadBytes)}) from PyPI. It’s licensed under {pack.license}: <a href={pack.terms} target="_blank" rel="noopener noreferrer">read the terms</a>.</p>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (termsOpen = false)}>Cancel</button>
    <button class="btn primary" onclick={accept}>Accept and install</button>
  {/snippet}
</Dialog>

<style>
  .pack { display: grid; gap: 10px; align-content: start; padding: 14px; border-radius: var(--r); background: rgb(255 255 255 / 0.025); border: 1px solid var(--line); min-width: 0; }
  .pack.active { border-color: rgb(212 255 90 / 0.25); }
  .head { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; }
  .head strong { font-weight: 600; }
  .summary { font-size: 0.86rem; color: var(--text-2); }
  .meta, .status, .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; }
  .meta .chip { height: 22px; font-size: 0.74rem; }
  .progress { display: grid; gap: 6px; }
  .progress-foot { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .unpacking { display: flex; align-items: center; gap: 8px; font-size: 0.84rem; color: var(--text-2); }
  .small { font-size: 0.8rem; }
  .warn-note, .error { display: flex; align-items: flex-start; gap: 8px; font-size: 0.84rem; overflow-wrap: anywhere; }
  .warn-note { color: var(--warning); }
  .error { color: var(--danger); }
  .warn-note :global(svg), .error :global(svg) { margin-top: 3px; flex: none; }
  .terms { font-size: 0.9rem; color: var(--text-2); line-height: 1.5; }
  .terms a { color: var(--text); text-decoration: underline; text-underline-offset: 3px; }
</style>
