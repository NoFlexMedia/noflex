<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Brain from "phosphor-svelte/lib/Brain";
  import { PhotoAnalysisModelsStore } from "$houdini";
  import { request } from "$lib/graphql.js";

  /**
   * Which of Photos' models this server runs, and for each that can't, the
   * files it's missing from the plugins' assets directory. Without them a
   * feature stays empty for everyone, which their pages say too.
   */
  const NAMES = { SEMANTIC: "Search by what’s in a photo", FACES: "People", PETS: "Pets", TEXT: "Text in photos", LABELS: "Labels", PLACES: "Places", DUPLICATES: "Duplicates" };

  let models = $state(null);
  let error = $state("");
  $effect(() => {
    request(new PhotoAnalysisModelsStore())
      .then((data) => (models = data.photoAnalysisModels))
      .catch((cause) => (error = cause instanceof Error ? cause.message : String(cause)));
  });
  let off = $derived((models ?? []).filter((m) => !m.available).length);
</script>

<section class="models">
  <header>
    <span class="glyph"><Brain size={20} /></span>
    <div>
      <h3>Models</h3>
      <p>What finds people, places and text in everyone’s photos on this server. {#if off}A model runs once its files are in the plugins’ assets folder (<code>plugin.assets_dir</code>): release bundles carry all but the face model, which <code>just server model-fetch</code> downloads for you.{/if}</p>
    </div>
  </header>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if models}
    <ul>
      {#each models as m (m.kind)}
        <li>
          <span class="name">{NAMES[m.kind] ?? m.kind}</span>
          {#if m.available}
            <span class="state ok">Running</span>
            <small class="mono">{m.model}</small>
          {:else}
            <span class="state warn">Not installed</span>
            {#if m.missing.length}<small>Missing <span class="mono">{m.missing.join(", ")}</span></small>{/if}
          {/if}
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
  li { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: 2px 12px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  li small { grid-column: 1 / -1; color: var(--text-3); font-size: 0.8rem; overflow-wrap: anywhere; }
  .name { font-weight: 600; font-size: 0.9rem; }
  .state { font-size: 0.78rem; font-weight: 600; }
  .state.ok { color: var(--success); }
  .state.warn { color: var(--warning); }
  header code { font-size: 0.84em; }
  .mono { font-family: var(--font-mono, ui-monospace, monospace); }
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
