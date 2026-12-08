<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import { failure, refetch } from "$lib/graphql.js";
  import { attempt, confirmAction, poll, toast } from "$lib/ui.svelte.js";
  import Segmented from "$components/ui/Segmented.svelte";
  import LocalModelForm from "./LocalModelForm.svelte";
  import ModelFolders from "./ModelFolders.svelte";

  /**
   * What computes the search index's vectors: the embedder's built-in model,
   * a model the admin chose, or an embeddings API; and where a local one
   * runs. `onchange` runs after anything that changes the index's status;
   * `navigate(tab)` switches the admin page's tab; without it, the link to
   * Acceleration isn't offered, as where the page already shows that.
   */
  let { onchange, navigate } = $props();

  const endpoint = graphql(`
    query EmbeddingEndpointSettings @cache(policy: NetworkOnly) {
      embeddingEndpoint { url model dimensions requestDimensions queryPrefix documentPrefix hasApiKey }
    }
  `);
  const localStore = graphql(`
    query LocalEmbeddingSettings @cache(policy: NetworkOnly) {
      localEmbedding {
        model { folder repo revision modelFile tokenizerFile pooling queryTemplate documentTemplate maxTokens truncateDimensions dimensions }
        builtinModelId builtinDimensions customModelsSupported
        modelsDirectory
        folders { name repo revision modelFiles tokenizerFile sizeBytes }
        download { repo revision modelFile folder phase bytesDone bytesTotal error }
        trial { phase error model { folder modelFile } }
      }
    }
  `);
  const saveEndpoint = graphql(`
    mutation SaveEmbeddingEndpoint($input: EmbeddingEndpointInput!) {
      setEmbeddingEndpoint(input: $input) { url dimensions }
    }
  `);
  const useBuiltin = graphql(`
    mutation UseBuiltinEmbeddingModel { useBuiltinEmbeddingModel }
  `);
  // Only the search workload's line, not the whole of `inference`, and not
  // on the indexing tab's poll: querying it loads ONNX Runtime on the server.
  const workloadsStore = graphql(`
    query SearchWorkload @cache(policy: NetworkOnly) {
      inference { workloads { id inUse fellBack } }
    }
  `);
  const POOLING = { AUTO: "Auto", MEAN: "Mean", CLS: "CLS" };

  let current = $derived($endpoint.data?.embeddingEndpoint);
  let local = $derived($localStore.data?.localEmbedding);
  let localError = $derived(local ? "" : failure($localStore));
  // Without an embedder plugin, an embeddings API is the only source there is.
  let source = $derived(current ? "api" : local?.model ? "own" : local?.builtinModelId ? "builtin" : "api");
  // Both answers decide the source, so nothing draws until they're in.
  let ready = $derived(($endpoint.data || failure($endpoint)) && (local || localError));

  const reloadLocal = () => refetch(localStore);
  // Forms close only once the new source is known, so the switch doesn't
  // flick back to the old one in between.
  const reloadAll = () => { onchange?.(); refetch(workloadsStore); return Promise.all([refetch(endpoint), reloadLocal()]); };

  $effect(() => { refetch(endpoint); reloadLocal(); refetch(workloadsStore); });
  let searchWorkload = $derived($workloadsStore.data?.inference.workloads.find((workload) => workload.id === "search"));

  // A download and a model's test both run on after their mutation returns;
  // `localEmbedding` follows them. A tick waits out a slow answer rather than
  // cancel it, as a newer request for the same query would, so progress
  // shows even on a slow server.
  let trial = $derived(local?.trial);
  let testing = $derived(trial?.phase === "TESTING");
  let fetching = false;
  const tick = async () => {
    if (fetching) return;
    fetching = true;
    try { await reloadLocal(); } finally { fetching = false; }
  };
  $effect(() => {
    if (testing || local?.download?.phase === "DOWNLOADING") return poll(tick, 1000);
  });

  // A finished trial stays reported until the next, so only one seen running
  // here (started in this form, or running when the page opened) reports
  // how it ended.
  let followingTrial = false;
  let trialError = $state("");
  $effect(() => {
    const phase = trial?.phase;
    if (phase === "TESTING") { followingTrial = true; return; }
    if (!followingTrial) return;
    followingTrial = false;
    if (phase === "SAVED") {
      toast("Model saved; reindexing", "success");
      reloadAll().then(() => { editingOwn = false; });
    } else if (phase === "FAILED") {
      trialError = trial.error || "the model failed its test";
    }
  });

  function trialStarted() {
    followingTrial = true;
    trialError = "";
    return reloadLocal();
  }

  // Picking a source only opens its form; nothing changes until it's saved.
  let editingApi = $state(false);
  let editingOwn = $state(false);
  // Remounts the model form, as when a download finishes into a new folder.
  let form = $state({ key: 0, folder: null });
  let view = $derived(editingApi ? "api" : editingOwn ? "own" : source);
  let shown = $state("builtin");
  $effect(() => { shown = view; });

  let sources = $derived([
    local?.builtinModelId && { value: "builtin", label: "Built-in model", hint: `${local.builtinModelId} · ${local.builtinDimensions} dimensions` },
    (local?.customModelsSupported || source === "own") && { value: "own", label: "Your own model" },
    { value: "api", label: "Embeddings API" },
  ].filter(Boolean));

  async function pick(next) {
    trialError = "";
    if (next === source) { editingApi = false; editingOwn = false; return; }
    if (next === "builtin") {
      const confirmed = await confirmAction({ title: `Use ${local.builtinModelId}?`, message: `Search embeds with the built-in model again${source === "api" ? ", and forgets the embeddings API" : ""}. The library is reindexed.`, confirmLabel: "Use built-in" });
      if (confirmed && (await attempt(() => useBuiltin.mutate(null), "Using the built-in model; reindexing"))) {
        await reloadAll();
        editingApi = false;
        editingOwn = false;
      } else {
        shown = view;
      }
      return;
    }
    if (next === "api") { editApi(); editingOwn = false; }
    else { editOwn(); editingApi = false; }
  }

  function editOwn(folder = null) {
    form = { key: form.key + 1, folder };
    editingOwn = true;
  }

  function downloaded(folder) {
    toast(`Downloaded ${folder}`, "success");
    if (shown === "own") editOwn(folder);
  }

  const blank = { url: "", apiKey: "", model: "", requestDimensions: "", queryPrefix: "", documentPrefix: "" };
  let draft = $state({ ...blank });
  let saving = $state(false);

  function editApi() {
    draft = current
      ? { ...blank, url: current.url, model: current.model, requestDimensions: current.requestDimensions ?? "", queryPrefix: current.queryPrefix, documentPrefix: current.documentPrefix }
      : { ...blank };
    editingApi = true;
  }

  async function saveApi(event) {
    event.preventDefault();
    saving = true;
    // An untouched key field keeps the saved key; see the input's note.
    const input = { url: draft.url, model: draft.model, apiKey: draft.apiKey || null, requestDimensions: draft.requestDimensions ? Number(draft.requestDimensions) : null, queryPrefix: draft.queryPrefix, documentPrefix: draft.documentPrefix };
    const saved = await attempt(() => saveEndpoint.mutate({ input }), "Embeddings API saved; reindexing");
    if (saved) { await reloadAll(); editingApi = false; }
    saving = false;
  }

  const short = (rev) => (rev && /^[0-9a-f]{40}$/.test(rev) ? rev.slice(0, 7) : rev);
</script>

{#if ready}
  {#if localError}<p class="error"><WarningCircle size={14} />Couldn’t read the local embedder: {localError}</p>{/if}

  {#if sources.length > 1}
    <div class="sub-head"><h3>Source</h3></div>
    <Segmented bind:value={shown} items={sources} label="Embedding source" size="sm" disabled={testing} onchange={pick} />
    {#if shown === "builtin" && local?.builtinModelId}
      <p class="source-note">Embeds with <span class="mono">{local.builtinModelId}</span> ({local.builtinDimensions} dimensions), which comes with the embedder plugin and runs on this server.</p>
    {:else if shown === "own"}
      <p class="source-note">Embeds with an ONNX model you download or copy into the models folder, on this server.</p>
    {:else if shown === "api"}
      <p class="source-note">Embeds with an OpenAI-compatible API, on whatever host serves it.</p>
    {/if}
  {/if}

  {#if testing && !editingOwn}
    <p class="testing" aria-live="polite"><span class="spinner sm"></span><span>Testing <span class="mono">{trial.model.folder}</span>. A large model’s first load takes a while.</span></p>
  {:else if trialError && !editingOwn}
    <p class="error" role="alert"><WarningCircle size={14} />{trialError.charAt(0).toUpperCase() + trialError.slice(1)}</p>
  {/if}

  {#if shown === "own" && local}
    {#if source === "own" && local.model && !editingOwn}
      {@const model = local.model}
      <dl class="kv in-use">
        <div><dt>Folder</dt><dd class="mono">{model.folder}</dd></div>
        {#if model.repo}<div><dt>Repository</dt><dd class="mono">{model.repo}{model.revision ? `@${short(model.revision)}` : ""}</dd></div>{/if}
        <div><dt>ONNX file</dt><dd class="mono">{model.modelFile}</dd></div>
        <div><dt>Pooling</dt><dd>{POOLING[model.pooling] ?? model.pooling}</dd></div>
        <div><dt>Dimensions</dt><dd>{model.dimensions}{model.truncateDimensions ? ` (first ${model.truncateDimensions} kept)` : ""}</dd></div>
        <div><dt>Max tokens</dt><dd>{model.maxTokens}</dd></div>
        <div class="full"><dt>Query template</dt><dd class="mono">{model.queryTemplate}</dd></div>
        <div class="full"><dt>Document template</dt><dd class="mono">{model.documentTemplate}</dd></div>
      </dl>
      <div class="actions">
        <button class="btn sm" onclick={() => editOwn()}>Edit</button>
        {#if local.builtinModelId}<button class="btn sm ghost" disabled={testing} onclick={() => { shown = "builtin"; pick("builtin"); }}>Use built-in</button>{/if}
      </div>
    {/if}
    <ModelFolders {local} reload={reloadLocal} ondownloaded={downloaded} />
    {#if editingOwn}
      {#key form.key}
        <LocalModelForm folders={local.folders} model={local.model} folder={form.folder} {testing} failed={trialError} onstarted={trialStarted} oncancel={() => { editingOwn = false; trialError = ""; }} />
      {/key}
    {/if}
  {/if}

  {#if shown === "api"}
    {#if editingApi}
      <form class="endpoint" onsubmit={saveApi}>
        <p class="privacy"><WarningCircle size={18} /><span>An embeddings API receives every title, overview and credit in your libraries, and everything searched for. Saving sends a test, and reindexes the library if the model changes.</span></p>
        <label class="field wide">Base URL<input class="mono" bind:value={draft.url} placeholder="https://api.openai.com/v1" spellcheck="false" autocomplete="off" required /></label>
        <label class="field">Model<input class="mono" bind:value={draft.model} placeholder="text-embedding-3-small" spellcheck="false" autocomplete="off" required /></label>
        <label class="field">API key<input class="mono" type="password" bind:value={draft.apiKey} placeholder={current?.hasApiKey ? "Saved; leave blank to keep" : "None"} autocomplete="off" /><small>A saved key is dropped if the URL changes, so it can't reach another host.</small></label>
        <label class="field">Dimensions<input type="number" min="1" step="1" inputmode="numeric" bind:value={draft.requestDimensions} placeholder="Model's default" /><small>Only for models that can shorten their vectors.</small></label>
        <label class="field">Query prefix<input class="mono" bind:value={draft.queryPrefix} placeholder="None" spellcheck="false" autocomplete="off" /><small>Some models expect one, such as <code>search_query: </code>.</small></label>
        <label class="field">Document prefix<input class="mono" bind:value={draft.documentPrefix} placeholder="None" spellcheck="false" autocomplete="off" /></label>
        <div class="actions">
          <button class="btn sm primary" disabled={saving || testing} title={testing ? "Wait for the model being tested" : undefined}>{#if saving}<span class="spinner sm"></span>{/if}Test and save</button>
          <button type="button" class="btn sm ghost" onclick={() => (editingApi = false)}>Cancel</button>
        </div>
      </form>
    {:else}
      <div class="actions"><button class="btn sm" onclick={editApi}>{current ? "Edit embeddings API" : "Use an embeddings API"}</button></div>
    {/if}
  {/if}

  {#if local && source !== "api" && shown !== "api" && (local.builtinModelId || local.model)}
    <div class="device-status">
      <p>{#if searchWorkload?.inUse}Runs on <span class="mono">{searchWorkload.inUse}</span>{:else}Not loaded yet{/if}</p>
      {#if navigate}<button class="btn sm ghost" onclick={() => navigate("acceleration")}>Change in Acceleration</button>{/if}
    </div>
    {#if searchWorkload?.fellBack}<p class="warn-note"><WarningCircle size={14} />It asked for an accelerator but runs on the CPU. Install an accelerator pack in Acceleration.</p>{/if}
  {/if}
{/if}

<style>
  .source-note { color: var(--text-3); font-size: 0.84rem; margin-top: 8px; }
  .testing { display: flex; align-items: center; gap: 8px; margin-top: 10px; font-size: 0.84rem; color: var(--text-2); overflow-wrap: anywhere; }
  .in-use { margin-top: 14px; }
  .endpoint { display: grid; gap: 14px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); margin-top: 16px; }
  .endpoint .wide, .endpoint .privacy { grid-column: 1 / -1; }
  .privacy { display: flex; gap: 10px; padding: 10px 12px; border-radius: var(--r-s); background: rgb(255 255 255 / 0.03); color: var(--warning); font-size: 0.86rem; }
  .privacy :global(svg) { flex: none; margin-top: 2px; }
  .actions { grid-column: 1 / -1; display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
  .device-status { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; font-size: 0.88rem; color: var(--text-2); margin-top: 14px; overflow-wrap: anywhere; }
  .warn-note, .error { display: flex; align-items: flex-start; gap: 8px; font-size: 0.84rem; margin-top: 10px; overflow-wrap: anywhere; }
  .warn-note { color: var(--warning); }
  .error { color: var(--danger); }
  .warn-note :global(svg), .error :global(svg) { margin-top: 3px; flex: none; }
</style>
