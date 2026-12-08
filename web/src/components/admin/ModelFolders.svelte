<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import StopCircle from "phosphor-svelte/lib/StopCircle";
  import Trash from "phosphor-svelte/lib/Trash";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import { bytes } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Select from "$components/ui/Select.svelte";
  import { ratio } from "./status/fmt.js";
  import Meter from "./status/Meter.svelte";

  /**
   * Downloading embedding models from Hugging Face and the models folder they
   * land in. `local` is `localEmbedding`, which the parent polls while a
   * download runs; `reload` refetches it, and `ondownloaded` gets the
   * folder of a download that finished here.
   */
  let { local, reload, ondownloaded } = $props();

  const lookup = graphql(`
    query HuggingFaceModel($repo: String!, $revision: String) @cache(policy: NetworkOnly) {
      huggingFaceModel(repo: $repo, revision: $revision) { repo revision modelFiles { path sizeBytes } hasTokenizer folder }
    }
  `);
  const startDownload = graphql(`
    mutation DownloadEmbeddingModel($repo: String!, $revision: String, $modelFile: String!) {
      downloadEmbeddingModel(repo: $repo, revision: $revision, modelFile: $modelFile) { folder phase }
    }
  `);
  const cancelDownload = graphql(`
    mutation CancelEmbeddingModelDownload { cancelEmbeddingModelDownload }
  `);
  const deleteFolder = graphql(`
    mutation DeleteEmbeddingModelFolder($name: String!) { deleteEmbeddingModelFolder(name: $name) }
  `);

  let repo = $state("");
  let revision = $state("");
  let hub = $state(null);
  let file = $state("");
  let looking = $state(false);
  let lookupError = $state("");
  let starting = $state(false);
  let cancelling = $state(false);
  let deleting = $state("");

  let download = $derived(local.download);
  let downloading = $derived(download?.phase === "DOWNLOADING");
  let inUse = $derived(local.model?.folder ?? null);
  // The folder a download started or seen running here lands in, so its
  // finish opens the model form; one that finished elsewhere doesn't.
  let awaiting = null;

  $effect(() => {
    if (!download) return;
    if (download.phase === "DOWNLOADING") awaiting = download.folder;
    else if (awaiting === download.folder) {
      awaiting = null;
      if (download.phase === "DONE") ondownloaded(download.folder);
    }
  });

  const preferredFile = (files) => (files.find((f) => f.path === "onnx/model.onnx") ?? files.find((f) => f.path === "model.onnx") ?? files[0])?.path ?? "";

  async function find(event) {
    event.preventDefault();
    looking = true;
    lookupError = "";
    try {
      const data = await request(lookup, { repo: repo.trim(), revision: revision.trim() || null });
      hub = data.huggingFaceModel;
      file = preferredFile(hub.modelFiles);
    } catch (cause) {
      hub = null;
      lookupError = cause instanceof Error ? cause.message : String(cause);
    }
    looking = false;
  }

  async function fetchModel() {
    starting = true;
    const started = await attempt(() => startDownload.mutate({ repo: hub.repo, revision: hub.revision, modelFile: file }));
    starting = false;
    // Houdini resolves to the whole result; the download is under `data`.
    if (started?.data) { awaiting = started.data.downloadEmbeddingModel.folder; hub = null; reload(); }
  }

  async function cancel() {
    cancelling = true;
    if (await attempt(() => cancelDownload.mutate(null), "Download cancelled")) { awaiting = null; await reload(); }
    cancelling = false;
  }

  async function remove(folder) {
    if (!(await confirmAction({ title: `Delete ${folder.name}?`, message: `Its ${bytes(folder.sizeBytes)} of files are removed from the models folder.`, confirmLabel: "Delete", danger: true }))) return;
    deleting = folder.name;
    if (await attempt(() => deleteFolder.mutate({ name: folder.name }), `Deleted ${folder.name}`)) await reload();
    deleting = "";
  }

  const fileCount = (n) => `${n} ONNX ${n === 1 ? "file" : "files"}`;
  const short = (rev) => (rev && /^[0-9a-f]{40}$/.test(rev) ? rev.slice(0, 7) : rev);
</script>

<div class="sub-head"><h3>Download from Hugging Face</h3></div>
{#if downloading}
  <div class="progress" aria-live="polite">
    <div class="progress-head">
      <span class="mono name">{download.repo} · {download.modelFile}</span>
      <span class="spacer"></span>
      <button class="btn sm ghost" onclick={cancel} disabled={cancelling}>{#if cancelling}<span class="spinner sm"></span>{:else}<StopCircle size={14} />{/if}Cancel</button>
    </div>
    <Meter pct={ratio(download.bytesDone, download.bytesTotal)} warn={101} bad={101} label="Download progress" />
    <p class="small faint tabular">{download.bytesTotal ? `${bytes(download.bytesDone)} of ${bytes(download.bytesTotal)}` : "Starting…"}</p>
  </div>
{:else}
  <form class="lookup" onsubmit={find}>
    <label class="field">Repository<input class="mono" bind:value={repo} placeholder="BAAI/bge-small-en-v1.5" spellcheck="false" autocomplete="off" required /></label>
    <label class="field">Revision<input class="mono" bind:value={revision} placeholder="main" spellcheck="false" autocomplete="off" /></label>
    <button class="btn sm" disabled={looking || !repo.trim()}>{#if looking}<span class="spinner sm"></span>{:else}<MagnifyingGlass size={14} />{/if}Look up</button>
  </form>
  {#if lookupError}<p class="error" role="alert"><WarningCircle size={14} />{lookupError}</p>{/if}
  {#if hub}
    <div class="found">
      <p class="small faint"><span class="mono">{hub.repo}</span> at <span class="mono">{short(hub.revision)}</span> · downloads to <span class="mono">{hub.folder}</span></p>
      {#if !hub.modelFiles.length}
        <p class="warn-note"><WarningCircle size={14} />This repository has no ONNX files.</p>
      {:else}
        <div class="pick">
          <label class="field grow">ONNX file<Select bind:value={file} items={hub.modelFiles.map((f) => ({ value: f.path, label: f.sizeBytes ? `${f.path} · ${bytes(f.sizeBytes)}` : f.path }))} label="ONNX file" /></label>
          <button class="btn sm primary" onclick={fetchModel} disabled={!hub.hasTokenizer || !file || starting}>{#if starting}<span class="spinner sm"></span>{:else}<DownloadSimple size={14} />{/if}Download</button>
        </div>
        {#if !hub.hasTokenizer}<p class="warn-note"><WarningCircle size={14} />Only models with a tokenizer.json work, and this repository has none.</p>{/if}
      {/if}
    </div>
  {/if}
  {#if download?.phase === "FAILED" && download.error}<p class="error"><WarningCircle size={14} />Downloading {download.repo} failed: {download.error}</p>{/if}
{/if}

<div class="sub-head"><h3>Models folder</h3></div>
{#if local.modelsDirectory}
  <p class="small faint">Downloads land in <span class="mono">{local.modelsDirectory}</span>. You can also copy a folder with an .onnx file and tokenizer.json there by hand.</p>
{:else}
  <p class="small faint">The server has no models folder.</p>
{/if}
{#if local.folders.length}
  <ul class="folders">
    {#each local.folders as folder (folder.name)}
      {@const busy = downloading && download.folder === folder.name}
      <li>
        <div class="folder-name">
          <span class="mono">{folder.name}</span>
          {#if folder.repo}<small class="faint">{folder.repo}{folder.revision ? ` @ ${short(folder.revision)}` : ""}</small>{/if}
        </div>
        <div class="folder-meta">
          <small class="faint tabular">{bytes(folder.sizeBytes)} · {fileCount(folder.modelFiles.length)}</small>
          {#if folder.name === inUse}<Chip label="In use" tone="success" />{/if}
          {#if busy}<Chip label="Downloading" tone="progress" />
          {:else if !folder.tokenizerFile}<Chip label="No tokenizer.json" tone="warning" />{/if}
          <button class="btn sm ghost" onclick={() => remove(folder)} disabled={folder.name === inUse || busy || deleting === folder.name} title={folder.name === inUse ? "Search uses this model" : undefined} aria-label="Delete {folder.name}">
            {#if deleting === folder.name}<span class="spinner sm"></span>{:else}<Trash size={14} />{/if}Delete
          </button>
        </div>
      </li>
    {/each}
  </ul>
{:else if local.modelsDirectory}
  <p class="empty-note">No models yet.</p>
{/if}

<style>
  .lookup { display: grid; gap: 12px; grid-template-columns: minmax(0, 2fr) minmax(0, 1fr) auto; align-items: end; }
  .lookup .btn { height: 42px; }
  @media (max-width: 560px) { .lookup { grid-template-columns: minmax(0, 1fr); } }
  .found { display: grid; gap: 10px; margin-top: 12px; }
  .pick { display: flex; flex-wrap: wrap; align-items: end; gap: 12px; }
  .pick .grow { flex: 1 1 240px; min-width: 0; }
  .pick .btn { height: 42px; }
  .progress { display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--r); border: 1px solid rgb(212 255 90 / 0.25); background: var(--accent-soft); }
  .progress-head { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .progress-head .name { overflow-wrap: anywhere; min-width: 0; }
  .folders { display: grid; gap: 8px; margin-top: 10px; }
  .folders li { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 6px 12px; padding: 8px 10px 8px 12px; border-radius: var(--r-s); background: rgb(255 255 255 / 0.025); border: 1px solid var(--line); }
  .folder-name { display: grid; gap: 2px; min-width: 0; overflow-wrap: anywhere; }
  .folder-name small { font-size: 0.78rem; }
  .folder-meta { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .small { font-size: 0.8rem; margin-top: 2px; }
  .warn-note, .error { display: flex; align-items: flex-start; gap: 8px; font-size: 0.84rem; overflow-wrap: anywhere; }
  .warn-note { color: var(--warning); }
  .error { color: var(--danger); margin-top: 10px; }
  .warn-note :global(svg), .error :global(svg) { margin-top: 3px; flex: none; }
</style>
