<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { failure, refetch } from "$lib/graphql.js";
  import { palette } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AnalysisNote from "$components/photos/AnalysisNote.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.results);
  let result = $derived(store ? $store : null);
  let hits = $derived(result?.data?.photoSearch ?? []);
  let assets = $derived(hits.map((hit) => hit.asset));
  let error = $derived(failure(result));
  // A search answers its best matches only, 200 at most.
  const MOST = 200;
  let asked = $derived(result?.variables?.first ?? 100);
  let more = $state(false);
  async function showMore() {
    more = true;
    try { await store.fetch({ variables: { query: data.query, first: MOST } }); } finally { more = false; }
  }
  const SEARCHED = ["SEMANTIC", "TEXT", "LABELS", "PLACES"];

  const WHY = { person: "Who’s in it", pet: "The pet in it", place: "Where it was taken", label: "What’s in it", text: "Its text", camera: "Its camera", date: "When it was taken", meaning: "What it shows" };
  const why = (hit) => WHY[hit.matchedFields[0]] ?? "";

  let summary = $derived(hits.length ? `${hits.length < asked ? "" : "The best "}${hits.length} ${hits.length === 1 ? "photo" : "photos"}` : null);

  let viewing = $derived(page.state.photo ?? null);
  const open = (asset) => pushState("", { photo: asset.workId });
</script>

<svelte:head><title>{data.query ? `${data.query} · ` : ""}Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader back title={data.query ? `“${data.query}”` : "Search"} subtitle={summary} />
  {#if !data.query}
    <State icon={MagnifyingGlass} title="Search your photos" message="Describe what’s in them, in any language — “dog on a beach”, “birthday cake” — or name a place, a person or pet you’ve named, the text in a photo, a month, or a camera." action={() => (palette.open = true)} actionLabel="Search" />
  {:else if error && !result?.data}
    <State kind="error" title="Search didn’t work" message={error} action={() => refetch(store)} />
  {:else if !result?.data}
    <div class="skeleton results" aria-busy="true"></div>
  {:else if !hits.length}
    <State icon={MagnifyingGlass} title="Nothing matches" message={`No photos match “${data.query}”. Photos are searchable once the server has read them, a little after they’re uploaded.`} />
    <div class="note"><AnalysisNote kinds={SEARCHED} /></div>
  {:else}
    <AnalysisNote kinds={SEARCHED} />
    <AssetGrid {assets} onopen={open} label={(asset) => why(hits.find((hit) => hit.asset.workId === asset.workId))} />
    {#if hits.length >= asked}
      <div class="more">
        {#if asked < MOST}
          <button class="btn" type="button" onclick={showMore} disabled={more}>{#if more}<span class="spinner sm"></span>{/if}Show more</button>
        {:else}
          <p>Only the {MOST} closest matches are shown. Add a word, a place or a year to narrow the search.</p>
        {/if}
      </div>
    {/if}
  {/if}
</div>

{#if viewing}
  <Viewer {assets} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  .note { display: flex; justify-content: center; }
  .more { display: flex; justify-content: center; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; text-align: center; }
  .skeleton.results { height: 50vh; border-radius: 12px; }
</style>
