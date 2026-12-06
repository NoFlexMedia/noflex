<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import MapPin from "phosphor-svelte/lib/MapPin";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import { PhotoPlaceMoreStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AssetGrid from "$components/photos/AssetGrid.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.assets);
  let placesStore = $derived(data.places);
  let result = $derived($store);
  let error = $derived(failure(result));
  // The first page comes with the page; the rest a page at a time.
  const PAGE = 300;
  let later = $state([]);
  let ended = $state(false);
  $effect(() => { void result.data; later = []; ended = false; });
  let assets = $derived([...(result.data?.photoPlaceAssets ?? []), ...later]);
  let loadingMore = $state(false);
  async function loadMore() {
    loadingMore = true;
    const page = await attempt(async () => (await request(new PhotoPlaceMoreStore(), { id: data.id, offset: assets.length })).photoPlaceAssets);
    loadingMore = false;
    if (!page) return;
    later = [...later, ...page];
    ended = page.length < PAGE;
  }
  let places = $derived($placesStore.data?.photoPlaces ?? []);
  let place = $derived(places.find((p) => p.tagId === data.id) ?? null);
  let total = $derived(Math.max(place?.assetCount ?? 0, assets.length));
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
    <PhotosHeader back title={place?.name ?? "Place"} subtitle={`${trail.length ? `${trail.join(" · ")} · ` : ""}${total.toLocaleString()} ${total === 1 ? "photo" : "photos"}`} />
    <AssetGrid {assets} onopen={open} />
    {#if assets.length < total && !ended}
      <div class="more">
        <span>{assets.length.toLocaleString()} of {total.toLocaleString()} shown</span>
        <button class="btn" type="button" onclick={loadMore} disabled={loadingMore}>{#if loadingMore}<span class="spinner sm"></span>{/if}Show more</button>
      </div>
    {/if}
  {/if}
</div>

{#if viewing}
  <Viewer {assets} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  .skeleton.grid { height: 50vh; border-radius: 12px; }
  .more { display: grid; justify-items: center; gap: 10px; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; }
</style>
