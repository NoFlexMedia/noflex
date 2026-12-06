<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import FolderSimplePlus from "phosphor-svelte/lib/FolderSimplePlus";
  import X from "phosphor-svelte/lib/X";
  import { AttachPhotoFolderStore, AttachedPhotoFoldersStore, DetachPhotoFolderStore, ImportPhotoFolderStore } from "$houdini";
  import { date } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { attempt, confirmAction, poll } from "$lib/ui.svelte.js";
  import FolderPicker from "./FolderPicker.svelte";

  /**
   * Server folders attached to `user`'s Photos library (`{ id, name }`):
   * read, never changed, with copies of what they hold imported into the
   * library, sealed if it's `encrypted`. Shows paths and counts, never
   * what's in them.
   */
  let { user, encrypted } = $props();

  let folders = $state(null);
  let error = $state("");
  async function load() {
    try {
      folders = (await request(new AttachedPhotoFoldersStore(), { userId: user.id })).attachedPhotoFolders;
      error = "";
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
  }
  $effect(() => { user.id; void load(); });
  const busy = (folder) => ["QUEUED", "RUNNING"].includes(folder.lastImport?.state);
  $effect(() => poll(() => { if (folders?.some(busy)) void load(); }, 2000));

  let picking = $state(false);
  async function attach(path) {
    const done = await attempt(() => request(new AttachPhotoFolderStore(), { userId: user.id, path }), `Importing from ${path}`);
    if (done) await load();
  }
  async function again(folder) {
    if (await attempt(() => request(new ImportPhotoFolderStore(), { folderId: folder.id }))) await load();
  }
  async function detach(folder) {
    const sure = await confirmAction({ title: "Detach this folder?", message: `${folder.path} stays as it is, and what it imported stays in ${user.name}’s library.`, confirmLabel: "Detach" });
    if (sure && (await attempt(() => request(new DetachPhotoFolderStore(), { folderId: folder.id })))) await load();
  }

  const STATE = { QUEUED: "Waiting to import", RUNNING: "Importing", DONE: "Imported", FAILED: "Stopped", CANCELLED: "Cancelled" };
  function summary(item) {
    if (!item) return "Not imported yet";
    const parts = [STATE[item.state] ?? item.state];
    if (item.total != null) parts.push(`${(item.imported + item.skipped + item.failed).toLocaleString()} of ${item.total.toLocaleString()}`);
    if (item.finishedAt) parts.push(date(item.finishedAt));
    return parts.join(" · ");
  }
</script>

<section class="attach">
  <header>
    <div>
      <h3>Server folders</h3>
      <p>Folders on the server whose photos and videos go into {user.name}’s library. They’re only read: the library keeps {encrypted ? "encrypted copies" : "its own copies"}, which don’t count against a storage limit.</p>
    </div>
    <button class="btn sm" type="button" onclick={() => (picking = true)}><FolderSimplePlus size={16} />Attach a folder…</button>
  </header>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if folders?.length}
    <ul>
      {#each folders as folder (folder.id)}
        <li>
          <div class="text">
            <span class="path" title={folder.path}>{folder.path}</span>
            <small class:failed={folder.lastImport?.state === "FAILED"}>{summary(folder.lastImport)}{#if folder.lastImport?.error} · {folder.lastImport.error}{/if}</small>
          </div>
          <button class="icon-btn" type="button" aria-label="Import what's new" disabled={busy(folder)} onclick={() => again(folder)}><ArrowsClockwise size={18} /></button>
          <button class="icon-btn" type="button" aria-label="Detach" onclick={() => detach(folder)}><X size={18} /></button>
        </li>
      {/each}
    </ul>
  {:else if folders}
    <p class="none">None attached.</p>
  {/if}
</section>

<FolderPicker bind:open={picking} title="Attach a folder" description={`Its photos and videos are copied into ${user.name}’s library; the folder isn’t changed.`} onpick={attach} />

<style>
  .attach { display: grid; gap: 12px; }
  header { display: flex; gap: 12px; align-items: flex-start; justify-content: space-between; flex-wrap: wrap; }
  h3 { font-size: 1rem; font-weight: 650; }
  header p { color: var(--text-2); font-size: 0.9rem; line-height: 1.5; margin-top: 4px; max-width: 56ch; }
  ul { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  li { display: flex; align-items: center; gap: 6px; padding: 8px 8px 8px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .text { display: grid; gap: 2px; min-width: 0; flex: 1; }
  .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 0.9rem; }
  small { color: var(--text-3); font-size: 0.8rem; }
  small.failed { color: var(--danger); }
  .none { color: var(--text-3); font-size: 0.9rem; }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
