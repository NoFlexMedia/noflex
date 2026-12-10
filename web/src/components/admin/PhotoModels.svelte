<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Brain from "phosphor-svelte/lib/Brain";
  import { DownloadPhotoAnalysisModelStore, PhotoAnalysisModelsStore, PhotoAnalysisModelsUpdatesStore } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { LiveQuery } from "$lib/liveQuery.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Meter from "./status/Meter.svelte";

  /**
   * Each of Photos' pinned models and where it stands: downloaded the first
   * time Photos needs it, or placed in the plugins' assets folder by hand. A
   * model whose license allows only research use waits for an administrator
   * to read its terms and accept them here.
   */
  const KINDS = { SEMANTIC: "Search by what’s in a photo", FACES: "People", PETS: "Pets", TEXT: "Text in photos", LABELS: "Labels", PLACES: "Places", DUPLICATES: "Duplicates", MUSIC: "Music by its sound, moods and styles" };
  const STATE = { READY: "Ready", DOWNLOADING: "Downloading", NOT_DOWNLOADED: "Not downloaded", FAILED: "Failed", DISABLED: "Off" };
  const TONE = { READY: "ok", DOWNLOADING: "busy", NOT_DOWNLOADED: "", FAILED: "bad", DISABLED: "warn" };

  const live = new LiveQuery(new PhotoAnalysisModelsStore(), [new PhotoAnalysisModelsUpdatesStore()], 5000);
  const download = new DownloadPhotoAnalysisModelStore();
  $effect(() => live.start());
  let models = $derived(live.data?.photoAnalysisModels ?? null);
  let busy = $state("");

  /** `m` waits on an administrator's terms. */
  const unaccepted = (m) => m.needsAcceptance && !m.accepted;
  const uses = (m) => m.kinds.map((kind) => KINDS[kind] ?? kind).join(", ");

  async function fetchModel(m) {
    busy = m.name;
    const done = await attempt(() => download.mutate({ name: m.name }), unaccepted(m) ? `Accepted ${m.name}’s terms; downloading it` : `Downloading ${m.name}`);
    busy = "";
    if (done) live.refresh();
  }
</script>

<section class="models">
  <header>
    <span class="glyph"><Brain size={20} /></span>
    <div>
      <h3>Models</h3>
      <p>What finds people, places and text in everyone’s photos, and hears what music sounds like. The server downloads each from its pinned source the first time it’s needed, and checks it against its hash. One placed in the plugins’ assets folder (<code>plugin.assets_dir</code>) is used instead.</p>
    </div>
  </header>
  {#if live.error && !models}
    <p class="error" role="alert">{live.error}</p>
  {:else if models}
    <ul>
      {#each models as m (m.name)}
        <li>
          <div class="head">
            <span class="name">{uses(m)}</span>
            <span class="state {TONE[m.state]}">{STATE[m.state] ?? m.state}</span>
          </div>
          <small class="mono">{m.name}{#if m.state === "READY" && m.sizeBytes}<span class="size">{` · ${bytes(m.sizeBytes)}`}</span>{/if}</small>
          {#if m.state === "DOWNLOADING"}
            {#if m.totalBytes}
              <Meter pct={(m.downloadedBytes / m.totalBytes) * 100} thin label="Downloaded" />
              <small>{bytes(m.downloadedBytes)} of {bytes(m.totalBytes)} · {Math.floor((m.downloadedBytes / m.totalBytes) * 100)}%</small>
            {:else}
              <small>{m.downloadedBytes ? `${bytes(m.downloadedBytes)} so far` : "Starting…"}</small>
            {/if}
          {:else if m.state === "FAILED"}
            <small class="why">{m.error}</small>
            <div class="actions"><button class="btn sm" disabled={busy === m.name} onclick={() => fetchModel(m)}>Try again</button></div>
          {:else if m.state === "NOT_DOWNLOADED"}
            <small>Downloads when {m.kinds.includes("MUSIC") ? "a music library" : "Photos"} first needs it.</small>
          {:else if m.state === "DISABLED" && !m.downloadable}
            <small>Comes with the server’s release bundle. Put <span class="mono">{m.name}/</span> in the assets folder to use it.</small>
          {:else if m.state === "DISABLED" && unaccepted(m)}
            <div class="terms">
              <p>This model’s license doesn’t let NoFlex ship it, so the server downloads it only once you accept its terms for this server.</p>
              <p><strong>License:</strong> {m.license}</p>
              <p><a href={m.source} target="_blank" rel="noreferrer noopener">Read its terms at the source</a></p>
            </div>
            <div class="actions"><button class="btn sm primary" disabled={busy === m.name} onclick={() => fetchModel(m)}>Accept and download</button></div>
          {:else if m.state === "DISABLED"}
            <small>Automatic downloads are off (<span class="mono">models.download</span>).</small>
            <div class="actions"><button class="btn sm" disabled={busy === m.name} onclick={() => fetchModel(m)}>Download now</button></div>
          {/if}
          {#if m.state !== "DISABLED" || !unaccepted(m)}<small class="license">{m.license}</small>{/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .models { display: grid; gap: 14px; }
  header { display: flex; gap: 12px; align-items: flex-start; }
  .glyph { display: grid; place-items: center; flex: none; width: 38px; height: 38px; border-radius: 12px; background: var(--surface-2); color: var(--text-2); }
  h3 { font-size: 1rem; font-weight: 650; }
  header p { color: var(--text-2); font-size: 0.9rem; line-height: 1.5; margin-top: 4px; }
  ul { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  li { display: grid; gap: 6px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  .head { display: flex; justify-content: space-between; align-items: baseline; gap: 12px; }
  li small { color: var(--text-3); font-size: 0.8rem; overflow-wrap: anywhere; }
  .name { font-weight: 600; font-size: 0.9rem; }
  .state { font-size: 0.78rem; font-weight: 600; color: var(--text-3); flex: none; }
  .state.ok { color: var(--success); }
  .state.busy { color: var(--accent); }
  .state.warn { color: var(--warning); }
  .state.bad { color: var(--danger); }
  .why { color: var(--danger) !important; }
  .terms { display: grid; gap: 4px; padding: 10px 12px; border-radius: var(--r); background: var(--surface-2); color: var(--text-2); font-size: 0.85rem; line-height: 1.45; }
  .terms a { color: var(--accent); }
  .actions { display: flex; justify-content: flex-end; }
  header code { font-size: 0.84em; }
  .size { font-family: var(--font); }
  .mono { font-family: var(--font-mono, ui-monospace, monospace); }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
