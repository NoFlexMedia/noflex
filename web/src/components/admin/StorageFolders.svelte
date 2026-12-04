<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Database from "phosphor-svelte/lib/Database";
  import FilmReel from "phosphor-svelte/lib/FilmReel";
  import Lightning from "phosphor-svelte/lib/Lightning";
  import Lock from "phosphor-svelte/lib/Lock";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { untrack } from "svelte";
  import { RestartServerStore, ServerInfoStore, SetStorageFolderStore, StorageSettingsStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import FolderPicker from "./FolderPicker.svelte";

  /** Where the server keeps its data, and moving it. `fresh` is for a server just set up. */
  let { fresh = false } = $props();

  const settingsQuery = new StorageSettingsStore();
  const setFolder = new SetStorageFolderStore();
  const restartServer = new RestartServerStore();

  const ABOUT = {
    DATA: { title: "Data", icon: Database, text: "The database, sign-in keys, recordings and optimized copies. Moves with everything in it." },
    CACHE: { title: "Cache", icon: Lightning, text: "Artwork, search and subtitles. Nothing moves: it fills again as needed." },
    TRANSCODE: { title: "Transcodes", icon: FilmReel, text: "Video being converted for playback. A fast disk with room helps." },
  };
  const SOURCE = { ENVIRONMENT: "Environment", CONFIG_FILE: "Config file", SYSTEM_FILE: "System config", DEFAULT: "Default" };

  let settings = $state(null);
  let failed = $state("");
  let editing = $state(null);
  let restarting = $state(false);

  async function load() {
    try {
      settings = (await request(settingsQuery)).storageSettings;
      failed = "";
    } catch (cause) {
      failed = cause.message;
    }
  }
  $effect(() => { untrack(load); });

  async function save(key, path) {
    const result = await attempt(() => setFolder.mutate({ key, path }));
    const next = result?.data?.setStorageFolder;
    if (!next) return;
    settings = next;
    editing = null;
    if (next.restartRequired) toast(`${ABOUT[key].title} folder saved. Restart to apply it.`, "success");
  }

  async function restart() {
    if (!(await attempt(() => restartServer.mutate(null)))) return;
    restarting = true;
    // Gone for a moment, and for as long as copying takes while the data folder moves.
    await new Promise((resolve) => setTimeout(resolve, 1500));
    for (;;) {
      try { await request(new ServerInfoStore(), {}, { metadata: { noRefresh: true, ownServer: true } }); break; } catch { await new Promise((resolve) => setTimeout(resolve, 1000)); }
    }
    restarting = false;
    await load();
    toast(settings?.lastError ? "The server restarted, but a folder couldn’t move." : "The server restarted with its new folders.", settings?.lastError ? "error" : "success");
  }

  const startAt = (location) => location.pending.replace(/[\\/][^\\/]*[\\/]?$/, "") || location.pending;
</script>

{#if failed && !settings}
  <p class="note error" role="alert"><WarningCircle size={16} />{failed}</p>
{:else if !settings}
  <div class="folders" aria-busy="true">{#each Array(3) as _}<div class="skeleton row"></div>{/each}</div>
{:else}
  {#if settings.lastError}<p class="note error" role="alert"><WarningCircle size={16} />{settings.lastError}</p>{/if}
  {#if fresh}<p class="note">Your server is brand new, so moving its data now is instant. Everything here can be changed later in Administration → Server.</p>{/if}
  <ul class="folders">
    {#each settings.locations as location (location.key)}
      {@const about = ABOUT[location.key]}
      {@const Glyph = about.icon}
      {@const moving = location.pending !== location.path}
      <li class:locked={!location.editable}>
        <span class="glyph"><Glyph size={18} /></span>
        <div class="body">
          <div class="head"><strong>{about.title}</strong><span class="chip" title="Where this value comes from">{SOURCE[location.source]}</span></div>
          <p>{about.text}</p>
          <code>{location.path}</code>
          {#if moving}<p class="moving"><ArrowRight size={13} />Moves to <code>{location.pending}</code> after a restart</p>{/if}
          {#if !location.editable}<p class="why"><Lock size={13} />{location.lockedReason}</p>{/if}
        </div>
        {#if location.editable}
          <div class="act">
            <button class="btn sm" onclick={() => (editing = location)}>Change…</button>
            {#if location.source === "CONFIG_FILE"}<button class="btn ghost sm" onclick={() => save(location.key, null)}>Use default</button>{/if}
          </div>
        {/if}
      </li>
    {/each}
  </ul>
  {#if settings.restartRequired}
    <div class="restart" role="status">
      <span><strong>Restart to apply.</strong> The server is unavailable for a moment{settings.locations.some((l) => l.key === "DATA" && l.pending !== l.path) ? ", and for as long as copying the data folder takes if it moves to another disk" : ""}.</span>
      <button class="btn primary sm" disabled={restarting} onclick={restart}>{#if restarting}<span class="spinner sm"></span>Restarting…{:else}<ArrowClockwise size={15} />Restart now{/if}</button>
    </div>
  {/if}
  {#if !settings.configWritable}<p class="file">Changes here are saved to <code>{settings.configFile}</code>, which the server can’t write.</p>{:else}<p class="file">Saved to <code>{settings.configFile}</code>.</p>{/if}
{/if}

<FolderPicker bind:open={() => !!editing, (next) => { if (!next) editing = null; }} title={editing ? `Move the ${ABOUT[editing.key].title.toLowerCase()} folder` : ""} description={editing?.key === "DATA" ? "Choose an empty folder, or type a new one. Everything moves there when the server restarts." : "Choose a folder, or type a new one. It’s used from the next restart."} start={editing ? startAt(editing) : ""} allowNew onpick={(path) => save(editing.key, path)} />

<style>
  .folders { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; container-type: inline-size; }
  .skeleton.row { height: 92px; border-radius: var(--r); }
  li { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; gap: 14px; align-items: start; padding: 14px; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); }
  .glyph { display: grid; place-items: center; width: 36px; height: 36px; border-radius: 11px; background: var(--surface-2); color: var(--text-2); flex: none; }
  .body { display: grid; gap: 4px; flex: 1; min-width: 0; }
  .head { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .head strong { font-size: 0.95rem; font-weight: 600; }
  .head .chip { height: 20px; font-size: 0.7rem; }
  .body > p { margin: 0; color: var(--text-3); font-size: 0.82rem; }
  .body > code { overflow-wrap: anywhere; color: var(--text-2); font-size: 0.82rem; }
  .moving { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; color: var(--accent) !important; }
  .moving code { color: var(--accent); overflow-wrap: anywhere; }
  .why { display: flex; gap: 6px; align-items: flex-start; }
  .why :global(svg) { flex: none; margin-top: 2px; }
  .act { display: grid; gap: 6px; justify-items: end; }
  .restart { display: flex; align-items: center; gap: 14px; justify-content: space-between; flex-wrap: wrap; margin-top: 12px; padding: 12px 14px; border-radius: var(--r); background: var(--accent-soft); color: var(--text-2); font-size: 0.86rem; }
  .restart strong { color: var(--text); }
  .note { display: flex; gap: 8px; align-items: flex-start; margin: 0 0 12px; color: var(--text-3); font-size: 0.86rem; }
  .note.error { color: var(--danger); }
  .note :global(svg) { flex: none; margin-top: 1px; }
  .file { margin: 12px 0 0; color: var(--text-3); font-size: 0.78rem; overflow-wrap: anywhere; }
  /* A card in a narrow column puts its buttons under the text, not beside it. */
  @container (max-width: 480px) {
    li { grid-template-columns: auto minmax(0, 1fr); }
    .act { grid-column: 2; display: flex; flex-wrap: wrap; justify-content: flex-start; }
  }
</style>
