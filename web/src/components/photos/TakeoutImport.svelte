<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import FileZip from "phosphor-svelte/lib/FileZip";
  import { onMount, untrack } from "svelte";
  import { CancelPhotoImportStore, PhotoImportsLiveStore } from "$houdini";
  import { bytes, date } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { followSubscription } from "$lib/live.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import { takeout } from "./takeout.svelte.js";

  /** Bringing a Google Takeout in; `onimported()` follows photos landing. */
  let { open = $bindable(false), onimported = null } = $props();

  let picker = $state();
  let chosen = $state([]);

  // Imports run on the server, for hours on a big library; follow live
  // updates over the WebSocket while active or open, with polling only as
  // a WebSocket-down fallback.
  onMount(() => void takeout.refresh().catch(() => {}));
  let following = $derived(open || takeout.active);
  $effect(() => {
    if (!following) return;
    if (untrack(() => open)) void takeout.refresh().catch(() => {});
    let previousImported = takeout.imports.reduce((sum, item) => sum + item.imported, 0);
    const live = new PhotoImportsLiveStore();
    return followSubscription(
      live,
      (data) => {
        const next = data?.photoImports;
        if (!next) return;
        takeout.imports = next;
        const imported = next.reduce((sum, item) => sum + item.imported, 0);
        const stillRunning = next.some((item) => item.state === "QUEUED" || item.state === "RUNNING");
        if (imported !== previousImported || !stillRunning) {
          previousImported = imported;
          onimported?.();
        }
      },
      () => {
        if (takeout.active) void takeout.refresh().then(() => onimported?.()).catch(() => {});
      },
      2000,
    );
  });

  function pick(event) {
    chosen = [...(event.currentTarget.files ?? [])].filter((file) => file.name.toLowerCase().endsWith(".zip"));
    event.currentTarget.value = "";
  }

  async function start() {
    const files = chosen;
    chosen = [];
    await takeout.send(files);
  }

  async function cancel(id) {
    takeout.stop();
    await attempt(() => request(new CancelPhotoImportStore(), { importId: id }));
    await takeout.refresh();
  }

  const STATE = { RECEIVING: "Waiting for its archives", QUEUED: "Waiting its turn", RUNNING: "Importing", DONE: "Done", FAILED: "Stopped", CANCELLED: "Cancelled" };
  const percent = (part, whole) => (whole ? Math.min(100, Math.round((part / whole) * 100)) : 0);
  let sentBytes = $derived(takeout.archives.reduce((sum, a) => sum + a.sent, 0));
  let totalBytes = $derived(takeout.archives.reduce((sum, a) => sum + a.size, 0));
</script>

<input class="picker" type="file" multiple accept=".zip,application/zip" bind:this={picker} onchange={pick} tabindex="-1" aria-hidden="true" />

<Dialog bind:open title="Import from Google Takeout" description="Bring your Google Photos library over, with its dates, places, favorites and albums." variant="sheet" width={500}>
  <div class="body">
    <ol class="steps">
      <li>At <strong>takeout.google.com</strong>, choose only <strong>Google Photos</strong> and export it as <strong>.zip</strong> files.</li>
      <li>Add every file of that export here at once: a photo’s details can be in a different file from the photo.</li>
    </ol>

    {#if takeout.sending}
      <section class="card" aria-live="polite">
        <div class="line"><strong>Sending {takeout.archives.length} {takeout.archives.length === 1 ? "archive" : "archives"}</strong><span>{bytes(sentBytes)} of {bytes(totalBytes)}</span></div>
        <span class="meter"><span style:width="{percent(sentBytes, totalBytes)}%"></span></span>
        <small>Keep this tab open until they’re sent. The import carries on without it.</small>
      </section>
    {:else if chosen.length}
      <section class="card">
        {#each chosen as file, index (`${file.name}\0${file.size}\0${file.lastModified}\0${index}`)}
          <div class="line"><span class="name"><FileZip size={16} />{file.name}</span><span>{bytes(file.size)}</span></div>
        {/each}
        <div class="row">
          <button class="btn ghost sm" type="button" onclick={() => (chosen = [])}>Clear</button>
          <button class="btn primary sm" type="button" onclick={start}>Import {chosen.length} {chosen.length === 1 ? "archive" : "archives"}</button>
        </div>
      </section>
    {:else}
      <button class="btn primary" type="button" onclick={() => picker.click()}><FileZip size={18} />Choose Takeout files…</button>
    {/if}
    {#if takeout.error}<p class="error" role="alert">{takeout.error}</p>{/if}

    {#if takeout.imports.length}
      <h3>Imports</h3>
      <ul class="imports">
        {#each takeout.imports as item (item.id)}
          <li class="card">
            <div class="line">
              <strong>{item.source === "TAKEOUT" ? "Google Takeout" : "Server folder"}</strong>
              <span>{date(item.createdAt, { dateStyle: "medium", timeStyle: "short" })}</span>
            </div>
            <div class="line"><span class="state" data-state={item.state}>{STATE[item.state] ?? item.state}</span>
              {#if item.total != null}<span>{(item.imported + item.skipped + item.failed).toLocaleString()} of {item.total.toLocaleString()}</span>{/if}
            </div>
            {#if item.state === "RUNNING" && item.total}
              <span class="meter"><span style:width="{percent(item.imported + item.skipped + item.failed, item.total)}%"></span></span>
            {/if}
            {#if item.total != null}
              <small>{item.imported.toLocaleString()} added · {item.skipped.toLocaleString()} already here{#if item.failed} · {item.failed.toLocaleString()} couldn’t be read{/if}</small>
            {/if}
            {#if item.error}<small class="error">{item.error}</small>{/if}
            {#if ["RECEIVING", "QUEUED", "RUNNING"].includes(item.state)}
              <button class="btn ghost sm cancel" type="button" onclick={() => cancel(item.id)}>Cancel</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</Dialog>

<style>
  .picker { display: none; }
  .body { display: grid; gap: 16px; }
  .steps { display: grid; gap: 8px; margin: 0; padding-left: 20px; color: var(--text-2); line-height: 1.5; font-size: 0.92rem; }
  .steps strong { color: var(--text); }
  .card { display: grid; gap: 8px; padding: 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .line { display: flex; justify-content: space-between; align-items: center; gap: 12px; font-size: 0.88rem; color: var(--text-2); }
  .line strong { color: var(--text); }
  .name { display: inline-flex; align-items: center; gap: 6px; min-width: 0; overflow-wrap: anywhere; color: var(--text); }
  .row { display: flex; justify-content: flex-end; gap: 8px; }
  small { color: var(--text-3); font-size: 0.8rem; }
  .meter { display: block; height: 6px; border-radius: 6px; background: var(--surface-2); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t) var(--ease-out); }
  h3 { font-size: 0.72rem; font-weight: 600; letter-spacing: 0.14em; text-transform: uppercase; color: var(--text-3); margin-top: 8px; }
  .imports { display: grid; gap: 10px; margin: 0; padding: 0; list-style: none; }
  .state[data-state="FAILED"] { color: var(--danger); }
  .state[data-state="DONE"] { color: var(--text); }
  .error { color: var(--danger); font-size: 0.88rem; }
  .cancel { justify-self: start; }
</style>
