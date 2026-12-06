<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import MapPin from "phosphor-svelte/lib/MapPin";
  import { untrack } from "svelte";
  import { PhotoPlaceMoreStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { ListTimeline } from "$lib/photos/list.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";

  let { data } = $props();
  let placesStore = $derived(data.places);

  // The place's photos as the timeline draws them, a page at a time; a new list for each place.
  let timeline = $state(null);
  let error = $state("");
  const read = (list) => list.refresh().catch((cause) => { error = cause.message; });
  $effect(() => {
    const id = data.id;
    const next = new ListTimeline(async (offset, first) => (await request(new PhotoPlaceMoreStore(), { id, offset, first })).photoPlaceAssets);
    untrack(() => {
      timeline = next;
      error = "";
      read(next);
    });
    return () => next.dispose();
  });
  let assets = $derived(timeline?.assets ?? []);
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
</script>

<svelte:head><title>{place?.name ?? "Place"} · Photos · NoFlex</title></svelte:head>

<div class="page">
  {#if error && !timeline?.loaded}
    <State kind="error" title="This place couldn’t load" message={error} action={() => { error = ""; read(timeline); }} />
  {:else if !timeline?.loaded}
    <div class="skeleton grid" aria-busy="true"></div>
  {:else if !assets.length}
    <State icon={MapPin} title="No photos here" message="None of your photos were taken here any more.">
      <a class="btn sm" href="/photos/places"><ArrowLeft size={16} />Places</a>
    </State>
  {:else}
    <PhotosHeader back title={place?.name ?? "Place"} subtitle={`${trail.length ? `${trail.join(" · ")} · ` : ""}${total.toLocaleString()} ${total === 1 ? "photo" : "photos"}`} />
    {#key timeline}<ScopeView {timeline} kind="place" />{/key}
    {#if timeline.more}
      <div class="more">
        <span>{assets.length.toLocaleString()} of {total.toLocaleString()} shown</span>
        <button class="btn" type="button" onclick={() => attempt(() => timeline.loadMore())} disabled={timeline.loadingMore}>{#if timeline.loadingMore}<span class="spinner sm"></span>{/if}Show more</button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .skeleton.grid { height: 50vh; border-radius: 12px; }
  .more { display: grid; justify-items: center; gap: 10px; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; }
</style>
