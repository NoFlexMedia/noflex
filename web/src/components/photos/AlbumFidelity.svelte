<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { SetPhotoAlbumFidelityStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  /** How the owner's photos in `album` are kept. `onsaved()` follows a save. */
  let { open = $bindable(false), album, onsaved } = $props();

  const CHOICES = [
    { value: "RULES", label: "As usual" },
    { value: "OPTIMIZED", label: "Storage saver" },
    { value: "ORIGINAL", label: "Original" },
  ];
  let choice = $state("RULES");
  let saving = $state(false);
  $effect(() => { if (open && album) choice = album.fidelity ?? "RULES"; });

  async function save() {
    saving = true;
    const fidelity = choice === "RULES" ? null : choice;
    const saved = await attempt(() => request(new SetPhotoAlbumFidelityStore(), { id: album.id, fidelity }), "Album saved");
    saving = false;
    if (saved) { open = false; onsaved?.(); }
  }
</script>

<Dialog bind:open title="Keep photos as" description="For your photos in this album. Others’ photos follow their own settings." width={460}>
  <div class="body">
    <Segmented bind:value={choice} items={CHOICES} label="Keep photos as" />
    <small>
      {#if choice === "ORIGINAL"}Your photos here keep their originals, whatever your library does, unless one says otherwise itself. Without your administrator’s leave to keep originals, they’re optimized anyway.
      {:else if choice === "OPTIMIZED"}Your photos here are kept as smaller AVIF and AV1 copies, their originals going after the grace period, unless one says otherwise itself.
      {:else}Your photos here follow the device they came from and your library’s setting.{/if}
    </small>
  </div>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" type="button" disabled={saving} onclick={save}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .body { display: grid; gap: 12px; }
  small { color: var(--text-3); font-size: 0.84rem; line-height: 1.45; }
</style>
