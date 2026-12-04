<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Dialog from "$components/ui/Dialog.svelte";
  import FolderBrowser from "./FolderBrowser.svelte";

  /**
   * A `FolderBrowser` in a dialog. `start` is where to open: the nearest
   * folder of it that exists. With `roots`, browsing stays inside one of them
   * and `onpick` gets the path relative to it, as an exclusion wants.
   */
  let { open = $bindable(false), title = "Choose a folder", description = "", start = "", roots = [], allowNew = false, onpick } = $props();

  let selection = $state(null);

  function pick() {
    if (!selection) return;
    onpick?.(selection);
    open = false;
  }
</script>

<Dialog bind:open {title} description={description || (roots.length ? "Skipped, with everything inside, in each library folder." : "Folders as the server sees them.")} width={560}>
  <FolderBrowser {start} {roots} {allowNew} inline={false} bind:selection />
  {#snippet footer()}
    <span class="picked" class:mono={selection} title={selection || undefined}>{selection ?? ""}</span>
    <button type="button" class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button type="button" class="btn primary" disabled={!selection} onclick={pick}>{roots.length ? "Exclude" : "Use this folder"}</button>
  {/snippet}
</Dialog>

<style>
  .picked { flex: 1; min-width: 0; align-self: center; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-3); }
</style>
