<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { failure, refetch } from "$lib/graphql.js";
  import State from "$components/State.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.results);
  let result = $derived(store ? $store : null);
  let hits = $derived(result?.data?.photoSearch ?? []);
  let assets = $derived(hits.map((hit) => hit.asset));
  let error = $derived(failure(result));

  const WHY = { person: "Who’s in it", pet: "The pet in it", place: "Where it was taken", label: "What’s in it", text: "Its text", camera: "Its camera", date: "When it was taken", meaning: "What it shows" };
  const why = (hit) => WHY[hit.matchedFields[0]] ?? "";

  let viewing = $derived(page.state.photo ?? null);
  const open = (asset) => pushState("", { photo: asset.workId });
</script>

<svelte:head><title>{data.query ? `${data.query} · ` : ""}Photos · NoFlex</title></svelte:head>

<div class="page">
  {#if !data.query}
    <State icon={MagnifyingGlass} title="Search your photos" message="Describe what’s in them, in any language — “dog on a beach”, “birthday cake” — or name a place, a person or pet you’ve named, the text in a photo, a month, or a camera." />
  {:else if error && !result?.data}
    <State kind="error" title="Search didn’t work" message={error} action={() => refetch(store)} />
  {:else if !result?.data}
    <div class="skeleton results" aria-busy="true"></div>
  {:else if !hits.length}
    <State icon={MagnifyingGlass} title="Nothing matches" message={`No photos match “${data.query}”. Photos are searchable once the server has read them, a little after they’re uploaded.`} />
  {:else}
    <p class="count">{hits.length} {hits.length === 1 ? "photo" : "photos"} for “{data.query}”</p>
    <AssetGrid {assets} onopen={open} label={(asset) => why(hits.find((hit) => hit.asset.workId === asset.workId))} />
  {/if}
</div>

{#if viewing}
  <Viewer {assets} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  .count { color: var(--text-2); margin: -6px 0 14px; font-size: 0.92rem; }
  .skeleton.results { height: 50vh; border-radius: 12px; }
</style>
