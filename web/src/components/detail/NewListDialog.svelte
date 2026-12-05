<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { createListWith } from "$lib/workActions.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /** A new playlist or collection (`kind`) with `work` in it. `onadded` follows a success. */
  let { open = $bindable(false), kind = "playlist", work, onadded = null } = $props();

  let title = $state("");
  let saving = $state(false);
  $effect(() => { if (open) title = ""; });

  async function save(event) {
    event.preventDefault();
    saving = true;
    const done = await createListWith(kind, title.trim(), work);
    saving = false;
    if (done) { open = false; onadded?.(); }
  }
</script>

<Dialog bind:open title={kind === "collection" ? "New collection" : "New playlist"} description="“{work?.title ?? ''}” goes in it." width={460}>
  <form id="new-list" class="stack" onsubmit={save}>
    <label class="field">Title<input bind:value={title} required placeholder={kind === "collection" ? "The Criterion shelf" : "Sunday night"} /></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="new-list" disabled={saving || !title.trim()}>{#if saving}<span class="spinner sm"></span>{/if}Create</button>
  {/snippet}
</Dialog>
