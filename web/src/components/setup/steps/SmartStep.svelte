<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Brain from "phosphor-svelte/lib/Brain";
  import Cpu from "phosphor-svelte/lib/Cpu";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import Images from "phosphor-svelte/lib/Images";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import { AdminInferenceStore } from "$houdini";
  import { failure, refetch } from "$lib/graphql.js";
  import EmbeddingSettings from "$components/admin/EmbeddingSettings.svelte";
  import InferenceWorkload from "$components/admin/InferenceWorkload.svelte";
  import MarkerSettings from "$components/admin/MarkerSettings.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  // What the server works out from the media on its own, and where its models run.
  const inference = new AdminInferenceStore();
  $effect(() => { refetch(inference); });
  let workloads = $derived($inference.data?.inference.workloads ?? null);
  // Photos' own models matter only once someone keeps photos; they wait in a fold.
  let general = $derived(workloads?.filter((workload) => !workload.id.startsWith("photos")) ?? []);
  let photos = $derived(workloads?.filter((workload) => workload.id.startsWith("photos")) ?? []);
</script>

<Step eyebrow="What it learns from your media" title="Search and skipping" lead="Once media is in, the server studies it in the background, on this machine. Two things come of that for everyone who watches." wide>
  <div class="s-grid">
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon on"><MagnifyingGlass size={20} /></span><div><h3>Search that understands</h3></div></div>
      <p>“A heist that goes wrong” finds <em>Heat</em>. A small language model reads each title’s story and finds the closest to what was asked, not just the same words.</p>
    </section>
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon on"><FastForward size={20} /></span><div><h3>Skip intro and credits</h3></div></div>
      <p>Intros, recaps and credits are found by comparing a season’s episodes with each other, and from providers who time them, so one press skips them.</p>
    </section>
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon ok"><ShieldCheck size={20} /></span><div><h3>Nothing leaves</h3></div></div>
      <p>Both run on this server. Your library, your searches and what you watch aren’t sent anywhere to do it.</p>
    </section>
  </div>

  <section class="s-section">
    <h2>Where models run</h2>
    <p>Each kind of model runs on the processor or on graphics hardware a pack can drive. Auto takes the fastest there is.</p>
    {#if workloads}
      <ul class="workloads">{#each general as workload (workload.id)}<InferenceWorkload {workload} reload={() => refetch(inference)} />{/each}</ul>
      {#if photos.length}
        <Learn title="Photos’ models ({photos.length})" icon={Images} controls>
          <ul class="workloads">{#each photos as workload (workload.id)}<InferenceWorkload {workload} reload={() => refetch(inference)} />{/each}</ul>
        </Learn>
      {/if}
    {:else if failure($inference)}
      <p class="s-status bad">{failure($inference)}</p>
    {:else}
      <div class="skeleton block"></div>
    {/if}
  </section>

  <Learn title="Choose a different search model" icon={Brain} controls>
    <p class="s-sub">The one that comes with the server suits most libraries. A larger model, or an embeddings service you run elsewhere, can understand more languages or subtler searches.</p>
    <EmbeddingSettings />
  </Learn>

  <Learn title="Skip marker settings" icon={SlidersHorizontal} controls>
    <MarkerSettings />
  </Learn>

  <Learn title="Why the processor is fine to start with" >
    <p>Indexing a library for search is a one-time job per title, and the built-in model is small: a few thousand titles take minutes on most processors. Search itself takes milliseconds.</p>
    <p>Finding markers compares episodes’ sound, which is light work that happens once per season. <strong>Graphics hardware matters most for Photos</strong>, where every picture is looked at for faces and text.</p>
    <p><Cpu size={14} /> Nothing here holds up playback: background work makes way for people watching. You’ll choose how much on the Priorities step.</p>
  </Learn>
</Step>

<style>
  /* One line each: what it is on the left, where it runs on the right. */
  .workloads { display: grid; gap: 6px; margin: 0; padding: 0; list-style: none; }
  .workloads > :global(li) { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: 2px 16px; padding: 10px 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  .workloads > :global(li > .head) { grid-column: 1; }
  .workloads > :global(li > .description) { grid-column: 1; font-size: 0.8rem; }
  .workloads > :global(li > .control) { grid-column: 2; grid-row: 1 / span 2; }
  .workloads > :global(li > .control > .small), .workloads > :global(li > .status) { display: none; }
  .workloads > :global(li > .warn-note) { grid-column: 1 / -1; }
  @media (max-width: 640px) { .workloads > :global(li) { grid-template-columns: 1fr; } .workloads > :global(li > .control) { grid-column: 1; grid-row: auto; } }
  .skeleton.block { height: 160px; }
  em { color: var(--text-2); }
  /* The admin panel's own frame would sit inside the fold's. */
  :global(.setup .learn .markers.panel) { padding: 0; border: 0; background: none; }
</style>
