<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { ChangeLockedFolderPassphraseStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { toast } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /** Changing the Locked Folder's passphrase, from its page or Account → Photos. */
  let { open = $bindable(false) } = $props();

  const MIN_CHARS = 6;

  let change = $state({ current: "", next: "", again: "" });
  let error = $state("");
  let busy = $state(false);
  $effect(() => { if (open) { change = { current: "", next: "", again: "" }; error = ""; } });

  async function save(event) {
    event.preventDefault();
    if (change.next.length < MIN_CHARS) { error = `Use at least ${MIN_CHARS} characters.`; return; }
    if (change.next !== change.again) { error = "The new ones don’t match."; return; }
    error = "";
    busy = true;
    try {
      await request(new ChangeLockedFolderPassphraseStore(), { current: change.current, new: change.next });
      open = false;
      toast("Passphrase changed", "success");
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
    }
  }
</script>

<Dialog bind:open title="Change passphrase" description="What’s in the folder stays as it is." width={420}>
  <form id="locked-passphrase" class="form" onsubmit={save}>
    <label class="field">Current passphrase<input type="password" autocomplete="current-password" bind:value={change.current} required /></label>
    <label class="field">New passphrase<input type="password" autocomplete="new-password" bind:value={change.next} minlength={MIN_CHARS} required /></label>
    <label class="field">New passphrase again<input type="password" autocomplete="new-password" bind:value={change.again} required /></label>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="locked-passphrase" disabled={busy}>{#if busy}<span class="spinner sm"></span>{/if}Change</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 14px; }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
