<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { graphql } from "$houdini";
  import Select from "$components/ui/Select.svelte";

  /**
   * Choosing a model from the models folder and how to embed with it.
   * `model` is the one in use, if any, to start from; `folder` preselects a
   * folder, such as one just downloaded. Saving only starts the server's test:
   * `onstarted` hears it began, and the parent follows it, passing `testing`
   * while it runs and `failed` with its error.
   */
  let { folders, model = null, folder = null, testing = false, failed = "", onstarted, oncancel } = $props();

  const save = graphql(`
    mutation SetLocalEmbeddingModel($input: LocalEmbeddingModelInput!) {
      setLocalEmbeddingModel(input: $input) { phase }
    }
  `);

  const PRESETS = [
    { name: "Plain", query: "{query}", document: "{title}. {text}" },
    { name: "E5", query: "query: {query}", document: "passage: {title}. {text}" },
    { name: "BGE", query: "Represent this sentence for searching relevant passages: {query}", document: "{title}. {text}" },
    { name: "Nomic", query: "search_query: {query}", document: "search_document: {title}. {text}" },
  ];
  const POOLING = [
    { value: "AUTO", label: "Auto", hint: "The model’s own pooling if it has one, else mean" },
    { value: "MEAN", label: "Mean", hint: "The average of every token" },
    { value: "CLS", label: "CLS", hint: "The first token, for BGE-style models" },
  ];

  let usable = $derived(folders.filter((f) => f.tokenizerFile && f.modelFiles.length));
  const preferredFile = (files) => files.find((f) => f === "onnx/model.onnx") ?? files.find((f) => f === "model.onnx") ?? files[0] ?? "";

  // The form starts from its props once; the parent remounts it to start over.
  function initial() {
    const start = folders.find((f) => f.name === folder && f.tokenizerFile && f.modelFiles.length) ?? usable.find((f) => f.name === model?.folder) ?? usable[0];
    if (model && start?.name === model.folder) {
      return { folder: model.folder, modelFile: model.modelFile, pooling: model.pooling, queryTemplate: model.queryTemplate, documentTemplate: model.documentTemplate, maxTokens: model.maxTokens, truncate: model.truncateDimensions ?? "" };
    }
    return { folder: start?.name ?? "", modelFile: preferredFile(start?.modelFiles ?? []), pooling: "AUTO", queryTemplate: PRESETS[0].query, documentTemplate: PRESETS[0].document, maxTokens: 256, truncate: "" };
  }
  let draft = $state(initial());
  // The server's messages are written for the admin; only the first letter needs raising.
  const sentence = (message) => message.charAt(0).toUpperCase() + message.slice(1);
  let saving = $state(false);
  let error = $state("");
  let chosen = $derived(usable.find((f) => f.name === draft.folder));

  function pickFolder(name) {
    const next = usable.find((f) => f.name === name);
    draft.modelFile = name === model?.folder ? model.modelFile : preferredFile(next?.modelFiles ?? []);
  }

  function applyPreset(preset) {
    draft.queryTemplate = preset.query;
    draft.documentTemplate = preset.document;
  }

  async function submit(event) {
    event.preventDefault();
    saving = true;
    error = "";
    const input = { folder: draft.folder, modelFile: draft.modelFile, pooling: draft.pooling, queryTemplate: draft.queryTemplate, documentTemplate: draft.documentTemplate, maxTokens: Number(draft.maxTokens), truncateDimensions: draft.truncate ? Number(draft.truncate) : null };
    try {
      await save.mutate({ input });
      await onstarted();
    } catch (cause) {
      error = cause instanceof Error ? cause.message : String(cause);
    }
    saving = false;
  }
</script>

<div class="sub-head"><h3>{model ? "Change model" : "Choose a model"}</h3></div>
{#if !usable.length}
  <p class="empty-note">No model in the models folder can be used yet. Download one, or copy a folder with an .onnx file and tokenizer.json into it.</p>
  <div class="actions"><button type="button" class="btn sm ghost" onclick={oncancel}>Cancel</button></div>
{:else}
  <form class="model-form" onsubmit={submit}>
    <label class="field">Folder<Select bind:value={draft.folder} onchange={pickFolder} items={usable.map((f) => ({ value: f.name, label: f.name, hint: f.repo ?? undefined }))} label="Folder" /></label>
    <label class="field">ONNX file<Select bind:value={draft.modelFile} items={(chosen?.modelFiles ?? []).map((f) => ({ value: f, label: f }))} label="ONNX file" /></label>
    <label class="field">Pooling<Select bind:value={draft.pooling} items={POOLING} label="Pooling" /><small>{POOLING.find((p) => p.value === draft.pooling)?.hint}</small></label>
    <div class="wide presets">
      <span class="faint">Templates</span>
      {#each PRESETS as preset (preset.name)}
        <button type="button" class="chip" class:accent={draft.queryTemplate === preset.query && draft.documentTemplate === preset.document} onclick={() => applyPreset(preset)}>{preset.name}</button>
      {/each}
    </div>
    <label class="field">Query template<input class="mono" bind:value={draft.queryTemplate} spellcheck="false" autocomplete="off" required /><small>Must include <code>{"{query}"}</code>, the search.</small></label>
    <label class="field">Document template<input class="mono" bind:value={draft.documentTemplate} spellcheck="false" autocomplete="off" required /><small>Must include <code>{"{title}"}</code> or <code>{"{text}"}</code>.</small></label>
    <label class="field">Max tokens<input type="number" min="16" max="2048" step="1" inputmode="numeric" bind:value={draft.maxTokens} required /><small>Longer text is cut to this.</small></label>
    <label class="field">Keep first dimensions<input type="number" min="1" step="1" inputmode="numeric" bind:value={draft.truncate} placeholder="All" /><small>Only for models trained for it (Matryoshka).</small></label>
    <p class="wide note">Saving tests the model on a search and two titles, then reindexes the library. The first load can take a minute.</p>
    {#if error || failed}<p class="wide error" role="alert"><WarningCircle size={14} />{sentence(error || failed)}</p>{/if}
    <div class="actions">
      <button class="btn sm primary" disabled={saving || testing || !draft.folder || !draft.modelFile}>{#if saving || testing}<span class="spinner sm"></span>Testing the model…{:else}Test and save{/if}</button>
      <button type="button" class="btn sm ghost" onclick={oncancel} disabled={saving}>{testing ? "Close" : "Cancel"}</button>
    </div>
  </form>
{/if}

<style>
  .model-form { display: grid; gap: 14px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); }
  /* A long folder name would otherwise widen its column under the next one. */
  .model-form > * { min-width: 0; }
  .wide, .actions { grid-column: 1 / -1; }
  .presets { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: 0.84rem; }
  .presets span { margin-right: 4px; }
  .presets .chip { cursor: pointer; transition: background var(--t) var(--ease-out), color var(--t); }
  .presets .chip:not(.accent):hover { background: var(--surface-3); color: var(--text); }
  .note { color: var(--text-3); font-size: 0.84rem; }
  .error { display: flex; align-items: flex-start; gap: 8px; color: var(--danger); font-size: 0.84rem; overflow-wrap: anywhere; }
  .error :global(svg) { margin-top: 3px; flex: none; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 4px; }
</style>
