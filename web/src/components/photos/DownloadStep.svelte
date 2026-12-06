<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { downloadStep } from "$lib/photos/privacy.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  // The one step before anything is saved: what to leave out of the files.
  // Asked through `downloadStep.ask`, and mounted in the Photos layout and in
  // Account → Photos (the export), which never show together.
  let pending = $derived(downloadStep.pending);
  // It shows over the photo viewer as any dialog does. Never portal it into
  // the viewer: bits-ui then leaves the page's pointer lock behind on close.
  let shown = $derived(downloadStep.shown);
  let exporting = $derived(shown?.kind === "export");
  let location = $state(true);
  let details = $state(false);
  $effect.pre(() => {
    if (!pending) return;
    location = pending.choice.location || pending.choice.details;
    details = pending.choice.details;
  });

  function go(event) {
    event.preventDefault();
    downloadStep.confirm({ location: location || details, details });
  }
</script>

<Dialog
  open={pending != null}
  onclose={() => downloadStep.cancel()}
  title={exporting ? "Export your library" : "Download"}
  description={exporting
    ? "Every photo and video, as a zip laid out like Google Takeout, with albums, edits and favorites in its sidecars. It’s your own backup, so it keeps where photos were taken; remove that if you’ll share the file."
    : null}
  width={440}
>
  <form id="download-step" class="form" onsubmit={go}>
    <label class="option">
      <input type="checkbox" class="switch" checked={location || details} disabled={details} onchange={(event) => (location = event.currentTarget.checked)} />
      <span><strong>Remove location</strong><small>GPS and place names in the files{exporting ? " and their sidecars" : ""}</small></span>
    </label>
    <label class="option">
      <input type="checkbox" class="switch" bind:checked={details} />
      <span><strong>Remove all other details (camera, dates…)</strong><small>Keeps only what the picture needs to show right, like its orientation, colours and HDR</small></span>
    </label>
    {#if shown?.others}<p class="note">Photos shared with you without their location come without it either way.</p>{/if}
    <p class="note quiet">Nothing is re-encoded: only the files’ details are rewritten. Files whose details can’t be removed in place, like RAWs, come as JPEG copies.</p>
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => downloadStep.cancel()}>Cancel</button>
    <button class="btn primary" form="download-step">{exporting ? "Export" : "Download"}</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 18px; }
  .option { display: flex; align-items: center; gap: 12px; cursor: pointer; }
  .option span { display: grid; gap: 2px; }
  .option strong { font-size: 0.92rem; font-weight: 600; }
  .option small { color: var(--text-3); font-size: 0.8rem; }
  .option:has(input:disabled) { cursor: default; }
  .note { color: var(--text-2); font-size: 0.85rem; }
  .quiet { color: var(--text-3); font-size: 0.8rem; }
</style>
