<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Key from "phosphor-svelte/lib/Key";
  import Warning from "phosphor-svelte/lib/Warning";
  import { ExportServerKeysStore, ServerKeyFilesStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /**
   * The server's key files, and saving a copy of each: without them its
   * encrypted libraries and Locked Folders can't be read, and with them and
   * its disks anyone can. An unencrypted library's files need neither.
   */
  let files = $state(null);
  let error = $state("");
  async function load() {
    try {
      files = (await request(new ServerKeyFilesStore())).serverKeyFiles;
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
  }
  void load();

  // Neither key is made until something needs it.
  const missing = (file) => file.name === "database.key"
    ? "None: this database was made before NoFlex encrypted its database, so it isn’t encrypted."
    : "Not made yet: it’s made when an encrypted library stores its first photo or a Locked Folder is set up.";

  let open = $state(false);
  let password = $state("");
  let busy = $state(false);
  let exportError = $state("");
  $effect(() => { if (open) { password = ""; exportError = ""; } });

  function save(name, base64) {
    const raw = atob(base64);
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    const url = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = name;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  async function exportKeys(event) {
    event.preventDefault();
    busy = true;
    exportError = "";
    try {
      const keys = (await request(new ExportServerKeysStore(), { password })).exportServerKeys;
      if (!keys.length) { exportError = "There’s nothing to back up yet: no key has been made."; return; }
      for (const key of keys) save(key.name, key.base64);
      open = false;
    } catch (cause) {
      exportError = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
      password = "";
    }
  }
</script>

<section class="backup">
  <header>
    <span class="glyph"><Key size={20} /></span>
    <div>
      <h3>Encryption keys</h3>
      <p>The database, every encrypted Photos library and every Locked Folder are encrypted on disk under these files. Lose them and those are gone for good, backups of the disks included; unencrypted libraries are ordinary files that need no key. Keep a copy somewhere apart from the server.</p>
    </div>
  </header>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if files}
    <ul>
      {#each files as file (file.name)}
        <li>
          <strong class="mono">{file.name}</strong>
          <span class="path mono" title={file.path}>{file.path}</span>
          <small>{file.exists ? file.protects : missing(file)}</small>
        </li>
      {/each}
    </ul>
    <button class="btn" type="button" onclick={() => (open = true)} disabled={!files.some((f) => f.exists)}><DownloadSimple size={18} />Back up keys…</button>
  {/if}
</section>

<Dialog bind:open title="Back up encryption keys" width={460}>
  <form id="export-keys" class="form" onsubmit={exportKeys}>
    <p class="warn"><Warning size={18} weight="fill" /><span>Anyone with these files and a copy of the server’s disks can read the database and every encrypted library’s photos, Locked Folders aside. Store them like a password: offline, or in a password manager, never beside the server’s own backups.</span></p>
    <label class="field">Your password<input type="password" autocomplete="current-password" bind:value={password} /></label>
    <small>To put one back, copy it into the server’s data folder under the same name, readable only by the server.</small>
    {#if exportError}<p class="error" role="alert">{exportError}</p>{/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="export-keys" disabled={busy}>{#if busy}<span class="spinner sm"></span>{/if}Download</button>
  {/snippet}
</Dialog>

<style>
  .backup { display: grid; gap: 14px; }
  header { display: flex; gap: 12px; align-items: flex-start; }
  .glyph { display: grid; place-items: center; flex: none; width: 38px; height: 38px; border-radius: 12px; background: var(--surface-2); color: var(--text-2); }
  h3 { font-size: 1rem; font-weight: 650; }
  header p { color: var(--text-2); font-size: 0.9rem; line-height: 1.5; margin-top: 4px; }
  ul { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  li { display: grid; gap: 2px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  .path { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { color: var(--text-3); font-size: 0.8rem; }
  .mono { font-family: var(--font-mono, ui-monospace, monospace); }
  .backup > .btn { justify-self: start; }
  .form { display: grid; gap: 14px; }
  .warn { display: flex; gap: 10px; padding: 12px 14px; border-radius: var(--r); background: var(--danger-soft); color: var(--text); font-size: 0.9rem; line-height: 1.5; }
  .warn :global(svg) { flex: none; color: var(--danger); margin-top: 2px; }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
