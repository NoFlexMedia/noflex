<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { graphql, PhotoConversionStore } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { attempt, poll } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import EncryptionChoice from "./EncryptionChoice.svelte";
  import { downloadPhotos } from "./download.js";

  /** `library` is `PhotoLibraryFields`, `policy` the viewer's `PhotoPolicy`; `onsaved(library)` follows a save. */
  let { open = $bindable(false), library, policy, onsaved } = $props();

  const update = graphql(`
    mutation SavePhotoLibrary($name: String!, $input: PhotoLibrarySettingsInput!) {
      renamePhotoLibrary(name: $name) { libraryId }
      updatePhotoLibrary(input: $input) { ...PhotoLibraryFields }
    }
  `);

  let form = $state(null);
  let saving = $state(false);
  $effect(() => {
    if (!open || !library) return;
    form = {
      name: library.library?.name ?? "Photos",
      fidelity: library.defaultFidelity,
      grace: library.originalGraceDays != null ? String(library.originalGraceDays) : "",
      pregenerate: library.pregeneratePreviews,
      encrypted: library.encrypted,
    };
  });

  // A change of encryption converts every file on the server, a photo at a
  // time; while the sheet is open its progress is asked after.
  let conversion = $state(null);
  let encryptedNow = $state(true);
  $effect(() => {
    if (!open || !library) return;
    conversion = library.conversion;
    encryptedNow = library.encrypted;
  });
  $effect(() => {
    if (!open || !conversion) return;
    return poll(async () => {
      const result = await request(new PhotoConversionStore(), {}).catch(() => null);
      const now = result?.photoLibrary;
      if (!now) return;
      conversion = now.conversion;
      encryptedNow = now.encrypted;
    }, 2000);
  });

  const FIDELITY = [
    { value: "OPTIMIZED", label: "Storage saver" },
    { value: "ORIGINAL", label: "Original" },
  ];

  async function save(event) {
    event.preventDefault();
    saving = true;
    const result = await attempt(
      () => update.mutate({
        name: form.name.trim() || "Photos",
        input: {
          defaultFidelity: form.fidelity,
          originalGraceDays: form.grace === "" ? null : Number(form.grace),
          pregeneratePreviews: form.pregenerate,
          encrypted: form.encrypted || !!policy?.requireEncryption,
        },
      }),
      "Photos settings saved",
    );
    saving = false;
    if (!result) return;
    onsaved?.(result.data.updatePhotoLibrary);
    open = false;
  }

  // The export asks what to leave out in a step of its own, in place of this sheet.
  function exportAll() {
    open = false;
    void attempt(() => downloadPhotos({ library: true }));
  }

  let used = $derived(library ? library.usage.storedBytes + library.usage.reservedBytes : 0);
</script>

<Dialog bind:open title="Photos settings" description="These apply across your whole library." variant="sheet" width={480}>
  {#if form}
    <form id="photo-settings" class="form" onsubmit={save}>
      <label class="field">Name<input bind:value={form.name} maxlength="100" required /></label>
      <fieldset>
        <legend>Storage</legend>
        <p class="usage">
          <span><strong>{used ? bytes(used) : "0 B"}</strong>{library.quotaBytes != null ? ` of ${bytes(library.quotaBytes)} used` : " used"}</span>
          {#if library.quotaBytes}<span class="meter"><span style:width="{Math.min(100, (used / library.quotaBytes) * 100)}%"></span></span>{/if}
          {#if library.usage.optimizedBytes}<small>{bytes(library.usage.originalBytes)} of originals, {bytes(library.usage.optimizedBytes)} kept with the storage saver</small>{/if}
        </p>
        <div class="field">
          New photos are kept as
          <Segmented bind:value={form.fidelity} items={policy?.allowOriginal ? FIDELITY : FIDELITY.slice(0, 1)} label="New photos are kept as" />
          <small>{form.fidelity === "ORIGINAL" ? "Exactly as uploaded, at full size." : "As a smaller AVIF or AV1 copy that looks the same; the original goes after the grace period."}{#if !policy?.allowOriginal} Your administrator keeps originals off.{/if}</small>
        </div>
        {#if form.fidelity === "OPTIMIZED"}
          <label class="field">Keep originals for<span class="suffix"><input type="number" min="0" max={library.maxOriginalGraceDays} step="1" inputmode="numeric" bind:value={form.grace} placeholder={String(library.maxOriginalGraceDays)} /><span>days</span></span><small>Time to change your mind and keep one at full size, up to {library.maxOriginalGraceDays} days.</small></label>
        {/if}
        <label class="toggle">
          <input type="checkbox" class="switch" bind:checked={form.pregenerate} disabled={!policy?.allowPregeneratedPreviews} />
          <span><strong>Make previews ahead of time</strong><small>{policy?.allowPregeneratedPreviews ? "Opening a photo is instant, for a little more disk." : "Your administrator has previews made when first opened."}</small></span>
        </label>
      </fieldset>
      <fieldset>
        <legend>On the server’s disk</legend>
        <EncryptionChoice bind:checked={form.encrypted} required={policy?.requireEncryption} />
        {#if conversion}
          <div class="converting" role="status">
            <span><span class="spinner sm"></span>{encryptedNow ? "Encrypting" : "Decrypting"} your photos: {(conversion.total - conversion.remaining).toLocaleString()} of {conversion.total.toLocaleString()} files</span>
            <span class="meter"><span style:width="{conversion.total ? ((conversion.total - conversion.remaining) / conversion.total) * 100 : 0}%"></span></span>
            <small>Every photo stays viewable meanwhile, and new ones arrive {encryptedNow ? "encrypted" : "unencrypted"}.</small>
          </div>
        {:else if library.encrypted !== form.encrypted}
          <small class="note">Saving {form.encrypted ? "encrypts" : "decrypts"} every photo already here, in the background.</small>
        {/if}
        </fieldset>
        <fieldset>
        <legend>Backup</legend>
        <div class="export">
          <span><strong>Export your library</strong><small>Every photo and video as one zip, with your albums, edits and favorites, laid out like Google Takeout so it imports back here or elsewhere.</small></span>
          <button class="btn" type="button" onclick={exportAll}>Export</button>
        </div>
      </fieldset>
    </form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="photo-settings" disabled={!form || saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 24px; }
  fieldset { display: grid; gap: 16px; margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 10px; font-size: 0.72rem; font-weight: 600; letter-spacing: 0.14em; text-transform: uppercase; color: var(--text-3); }
  .usage { display: grid; gap: 8px; color: var(--text-2); font-size: 0.9rem; }
  .usage strong { color: var(--text); }
  .meter { height: 6px; border-radius: 6px; background: var(--surface-2); overflow: hidden; }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t) var(--ease-out); }
  .converting { display: grid; gap: 8px; color: var(--text-2); font-size: 0.86rem; }
  .converting > span:first-child { display: inline-flex; align-items: center; gap: 8px; color: var(--text); }
  .converting small, .note { color: var(--text-3); font-size: 0.8rem; }
  .toggle { display: flex; align-items: center; gap: 12px; cursor: pointer; }
  .toggle span { display: grid; }
  .toggle strong { font-size: 0.9rem; font-weight: 600; }
  .toggle small { color: var(--text-3); font-size: 0.8rem; }
  .export { display: flex; align-items: center; gap: 14px; }
  .export span { display: grid; gap: 2px; flex: 1; }
  .export strong { font-size: 0.9rem; font-weight: 600; }
  .export small { color: var(--text-3); font-size: 0.8rem; }
  .suffix { position: relative; display: block; }
  .suffix span { position: absolute; right: 13px; top: 50%; translate: 0 -50%; color: var(--text-3); font-size: 0.84rem; pointer-events: none; }
  .suffix input { padding-right: 52px !important; }
</style>
