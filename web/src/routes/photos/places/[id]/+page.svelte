<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import MapPin from "phosphor-svelte/lib/MapPin";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { failure, refetch } from "$lib/graphql.js";
  import State from "$components/State.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.assets);
  let placesStore = $derived(data.places);
  let result = $derived($store);
  let error = $derived(failure(result));
  let assets = $derived(result.data?.photoPlaceAssets ?? []);
  let places = $derived($placesStore.data?.photoPlaces ?? []);
  let place = $derived(places.find((p) => p.tagId === data.id) ?? null);
  // "Paris · Île-de-France · France"
  let trail = $derived.by(() => {
    const names = [];
    let at = place;
    while (at) {
      names.push(at.name);
      at = places.find((p) => p.tagId === at.parentId);
    }
    return names.slice(1);
  });

  let viewing = $derived(page.state.photo ?? null);
  const open = (asset) => pushState("", { photo: asset.workId });
</script>

<svelte:head><title>{place?.name ?? "Place"} · Photos · NoFlex</title></svelte:head>

<div class="page">
  {#if error && !result.data}
    <State kind="error" title="This place couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !result.data}
    <div class="skeleton grid" aria-busy="true"></div>
  {:else if !assets.length}
    <State icon={MapPin} title="No photos here" message="None of your photos were taken here any more.">
      <a class="btn sm" href="/photos/places"><ArrowLeft size={16} />Places</a>
    </State>
  {:else}
    <header class="page-head">
      <div>
        <h1>{place?.name ?? "Place"}</h1>
        <p>{trail.length ? `${trail.join(" · ")} · ` : ""}{assets.length} {assets.length === 1 ? "photo" : "photos"}</p>
      </div>
    </header>
    <AssetGrid {assets} onopen={open} />
  {/if}
</div>

{#if viewing}
  <Viewer {assets} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  .skeleton.grid { height: 50vh; border-radius: 12px; }
</style>
