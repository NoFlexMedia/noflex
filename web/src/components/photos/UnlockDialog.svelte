<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { UnlockLockedFolderStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /** Asks for the Locked Folder's passphrase; `onunlocked(folder)` follows. */
  let { open = $bindable(false), reason = "", portal = undefined, onunlocked } = $props();

  let passphrase = $state("");
  let error = $state("");
  let busy = $state(false);
  $effect(() => { if (open) { passphrase = ""; error = ""; } });

  async function submit(event) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      const data = await request(new UnlockLockedFolderStore(), { passphrase });
      open = false;
      onunlocked?.(data.unlockLockedFolder);
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
      passphrase = "";
    }
  }
</script>

<Dialog bind:open {portal} title="Unlock your Locked Folder" description={reason || "It stays unlocked on this device for ten minutes."} width={420}>
  <form id="unlock-folder" class="form" onsubmit={submit}>
    <!-- svelte-ignore a11y_autofocus -->
    <label class="field">Passphrase<input type="password" autocomplete="current-password" bind:value={passphrase} required autofocus /></label>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="unlock-folder" disabled={busy || !passphrase}>{#if busy}<span class="spinner sm"></span>{/if}Unlock</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 12px; }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
