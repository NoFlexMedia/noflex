<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import LockSimpleOpen from "phosphor-svelte/lib/LockSimpleOpen";
  import Warning from "phosphor-svelte/lib/Warning";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { onMount } from "svelte";
  import { AdminDatabaseEncryptionStore, ServerInfoStore, SetAdminDatabaseEncryptionStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Choices from "$components/ui/Choices.svelte";
  import Dialog from "$components/ui/Dialog.svelte";

  /**
   * Whether the database is encrypted at rest. Changing it rewrites the
   * database whole while the server restarts, so it's confirmed first and
   * the server is waited out after.
   */
  let state = $state(null);
  let error = $state("");
  let choice = $state(null);
  let asking = $state(false);
  let busy = $state(false);
  let restarting = $state(false);

  async function load() {
    try {
      state = (await request(new AdminDatabaseEncryptionStore())).databaseEncryption;
      choice = state.encrypted ? "ON" : "OFF";
      error = "";
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
  }
  onMount(load);

  const ITEMS = [
    { value: "ON", title: "Encrypted", body: "A stolen disk or a copied backup gives nothing away without database.key.", icon: LockSimple, note: "Recommended" },
    { value: "OFF", title: "Not encrypted", body: "Anything that can read the data folder can read accounts and history, but there’s no key to lose.", icon: LockSimpleOpen },
  ];

  function pick(next) {
    if (!state || (next === "ON") === state.encrypted) return;
    asking = true;
  }
  function cancel() {
    asking = false;
    choice = state?.encrypted ? "ON" : "OFF";
  }

  async function apply() {
    busy = true;
    const encrypted = choice === "ON";
    const result = await attempt(() => request(new SetAdminDatabaseEncryptionStore(), { encrypted }));
    busy = false;
    asking = false;
    if (!result) { choice = state.encrypted ? "ON" : "OFF"; return; }
    restarting = true;
    // The server answers, then restarts and rewrites the database before it opens again.
    await new Promise((resolve) => setTimeout(resolve, 1500));
    for (;;) {
      try { await request(new ServerInfoStore(), {}, { metadata: { noRefresh: true, ownServer: true } }); break; } catch { await new Promise((resolve) => setTimeout(resolve, 1000)); }
    }
    await load();
    restarting = false;
    if (state?.lastError) toast("The database couldn’t be rewritten, so it was left as it was.", "error");
    else toast(state?.encrypted ? "The database is encrypted. Back up database.key." : "The database is no longer encrypted.", "success");
  }
</script>

<div class="encryption">
  {#if error && !state}
    <p class="note error" role="alert"><WarningCircle size={16} />{error}</p>
  {:else if !state}
    <div class="skeleton" aria-busy="true"></div>
  {:else}
    <Choices bind:value={choice} items={ITEMS} label="Database encryption" columns={2} disabled={restarting} onchange={pick} />
    {#if restarting}
      <p class="note" role="status"><span class="spinner sm"></span>Restarting and rewriting the database. This takes a few seconds on a new server, longer on a big one.</p>
    {:else if state.lastError}
      <p class="note error" role="alert"><WarningCircle size={16} />The last change didn’t apply, so nothing was lost: {state.lastError}</p>
    {/if}
  {/if}
</div>

<Dialog bind:open={asking} title={choice === "ON" ? "Encrypt the database?" : "Stop encrypting the database?"} width={460} onclose={cancel}>
  <div class="ask">
    {#if choice === "ON"}
      <p>The server restarts and rewrites its database encrypted under a new <code>database.key</code>. It’s unreachable while it does: seconds now, longer once it holds a big library.</p>
      <p class="warn"><Warning size={18} weight="fill" /><span>From then on the database opens only with that key. Back it up below once the server is back.</span></p>
    {:else}
      <p>The server restarts and rewrites its database unencrypted, then sets <code>database.key</code> aside as <code>database.key.retired-…</code>, which backups made until now still need. It’s unreachable while it does: seconds now, longer once it holds a big library.</p>
      <p class="warn"><Warning size={18} weight="fill" /><span>Anyone who can read the data folder, or one of its backups, can then read accounts, watch history and the keys plugins keep. Encrypted photos stay encrypted under their own key.</span></p>
    {/if}
  </div>
  {#snippet footer()}
    <button class="btn ghost" onclick={cancel}>Cancel</button>
    <button class="btn primary" disabled={busy} onclick={apply}>{#if busy}<span class="spinner sm"></span>{/if}{choice === "ON" ? "Encrypt and restart" : "Stop and restart"}</button>
  {/snippet}
</Dialog>

<style>
  .encryption { display: grid; gap: 12px; }
  .skeleton { height: 96px; border-radius: var(--r-l); }
  .note { display: flex; align-items: center; gap: 8px; color: var(--text-2); font-size: 0.88rem; line-height: 1.5; }
  .note.error { color: var(--danger); }
  .note :global(svg) { flex: none; }
  .ask { display: grid; gap: 12px; color: var(--text-2); font-size: 0.92rem; line-height: 1.55; }
  code { font-size: 0.85em; color: var(--text); }
  .warn { display: flex; gap: 10px; padding: 12px 14px; border-radius: var(--r); background: var(--warning-soft); color: var(--text); }
  .warn :global(svg) { flex: none; color: var(--warning); margin-top: 2px; }
</style>
