<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MapPin from "phosphor-svelte/lib/MapPin";
  import X from "phosphor-svelte/lib/X";
  import { PhotoAssetsByIdStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { ListTimeline } from "$lib/photos/list.svelte.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import PlacesMap from "$components/photos/PlacesMap.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";

  let { data } = $props();
  let store = $derived(data.places);
  let result = $derived($store);
  let error = $derived(failure(result));
  let places = $derived(result.data?.photoPlaces ?? []);
  let mapStore = $derived(data.map);
  let mapData = $derived($mapStore.data);
  let hasMap = $derived(!!mapData?.photoMap && mapData.photoMapPoints.length > 0);

  // ---- A dot picked on the map: its photos, beside it, as the timeline draws them ----
  // Without one, the places themselves: on a whole-world map, the photos in view
  // would be the timeline over again.
  const MOST = 500;
  let picked = $state(null);
  function select(ids) {
    const timeline = new ListTimeline(async (offset, first) => {
      const slice = ids.slice(offset, offset + first);
      const found = [];
      for (let at = 0; at < slice.length; at += MOST) {
        found.push(...(await request(new PhotoAssetsByIdStore(), { workIds: slice.slice(at, at + MOST) })).photoAssets);
      }
      return found;
    }, 120);
    picked?.timeline.dispose();
    picked = { count: ids.length, timeline, error: "" };
    const current = picked;
    timeline.refresh().catch((cause) => { current.error = cause.message; });
  }
  function clear() {
    picked?.timeline.dispose();
    picked = null;
  }

  // Countries, each with its cities (by way of their regions), most photographed first.
  let countries = $derived.by(() => {
    const byId = new Map(places.map((place) => [place.tagId, place]));
    const countryOf = (place) => {
      let at = place;
      while (at?.parentId && byId.has(at.parentId)) at = byId.get(at.parentId);
      return at;
    };
    return places
      .filter((place) => place.level === 0)
      .map((country) => ({
        country,
        cities: places
          .filter((place) => place.level === 2 && countryOf(place)?.tagId === country.tagId)
          .map((city) => ({ city, region: byId.get(city.parentId)?.level === 1 ? byId.get(city.parentId) : null })),
      }));
  });
</script>

<svelte:head><title>Places · Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader title="Places" back="phone" subtitle={countries.length ? `${countries.length} ${countries.length === 1 ? "country" : "countries"} · ${places.filter((place) => place.level === 2).length} places` : null} />
  {#if error && !result.data}
    <State kind="error" title="Places couldn’t load" message={error} action={() => refetch(store)} />
  {:else if !result.data}
    <div class="explore" class:with-map={true} aria-busy="true"><div class="skeleton map-col"></div><div class="skeleton side-col"></div></div>
  {:else if !places.length && !hasMap}
    <State icon={MapPin} title="No places yet" message="Photos that say where they were taken show up here by city, region and country. Phones keep the place only when the camera app is allowed to use location." />
  {:else}
    <div class="explore" class:with-map={hasMap}>
      {#if hasMap}
        <div class="map-col"><PlacesMap map={mapData.photoMap} points={mapData.photoMapPoints} selected={!!picked} onselect={select} /></div>
      {/if}
      <div class="side-col">
        {#if picked}
          <div class="filter">
            <span class="pill"><MapPin size={15} weight="fill" />{picked.count.toLocaleString()} {picked.count === 1 ? "photo" : "photos"} here<button class="pill-clear" type="button" aria-label="Show all places" title="Show all places" onclick={clear}><X size={12} weight="bold" /></button></span>
          </div>
          {#if picked.error && !picked.timeline.loaded}
            <State kind="error" compact title="These photos couldn’t load" message={picked.error} action={() => { picked.error = ""; picked.timeline.refresh().catch((cause) => (picked.error = cause.message)); }} />
          {:else if !picked.timeline.loaded}
            <div class="skeleton photos" aria-busy="true"></div>
          {:else if !picked.timeline.months.length}
            <State compact icon={MapPin} title="Nothing to show here" message="These photos are in the trash or the Locked Folder now." />
          {:else}
            {#key picked.timeline}<ScopeView timeline={picked.timeline} kind="map" />{/key}
            {#if picked.timeline.more}
              <div class="more">
                <span>{picked.timeline.assets.length.toLocaleString()} of {picked.count.toLocaleString()} shown</span>
                <button class="btn" type="button" onclick={() => attempt(() => picked.timeline.loadMore())} disabled={picked.timeline.loadingMore}>{#if picked.timeline.loadingMore}<span class="spinner sm"></span>{/if}Show more</button>
              </div>
            {/if}
          {/if}
        {:else}
          {#if hasMap}<p class="lead">Pick a dot on the map to see the photos taken there.</p>{/if}
          {#each countries as { country, cities } (country.tagId)}
            <section>
              <h2><a href="/photos/places/{country.tagId}">{country.name}</a> <small>{country.assetCount}</small></h2>
              <ul class="cards">
                {#each cities as { city, region } (city.tagId)}
                  <li>
                    <a class="card" href="/photos/places/{city.tagId}">
                      <span class="cover">
                        {#if city.cover?.thumbhash}<canvas use:thumbhash={city.cover.thumbhash} aria-hidden="true"></canvas>{/if}
                        {#if city.cover?.thumbUrl}<img src={mediaUrl(city.cover.thumbUrl)} alt="" loading="lazy" />{/if}
                      </span>
                      <strong>{city.name}</strong>
                      <small>{region ? `${region.name} · ` : ""}{city.assetCount} {city.assetCount === 1 ? "photo" : "photos"}</small>
                    </a>
                  </li>
                {/each}
              </ul>
            </section>
          {/each}
          {#if places.length}<p class="credit">Place names from <a href="https://www.geonames.org" target="_blank" rel="noreferrer">GeoNames</a>, CC BY 4.0.</p>{/if}
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  /* Stacked on a phone; side by side once there's room, the map held in place while the photos scroll. */
  .explore { display: grid; gap: 22px; }
  .map-col { height: min(52vh, 460px); }
  @media (min-width: 1100px) {
    .explore.with-map { grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr); gap: 28px; align-items: start; }
    .with-map .map-col { position: sticky; top: calc(var(--topbar-h) + 16px); height: calc(100dvh - var(--topbar-h) - 40px); max-height: 900px; }
  }
  .skeleton.map-col { border-radius: var(--r-l); }
  .skeleton.side-col { height: 40vh; border-radius: var(--r-l); }
  .skeleton.photos { height: 50vh; border-radius: var(--r-l); }
  .side-col { min-width: 0; }
  .lead { color: var(--text-2); font-size: 0.92rem; margin-bottom: 18px; }
  .filter { position: sticky; top: calc(var(--topbar-h) + 8px); z-index: 3; display: flex; margin-bottom: 6px; }
  .pill { position: relative; display: inline-flex; align-items: center; gap: 7px; height: 34px; padding: 0 34px 0 12px; border: 1px solid rgb(212 255 90 / 0.4); border-radius: 99px; background: var(--accent-soft); color: var(--text); font-size: 0.86rem; font-weight: 600; backdrop-filter: blur(14px); animation: pill-in 300ms var(--ease-spring); }
  .pill :global(svg:first-child) { color: var(--accent); }
  @keyframes pill-in { from { scale: 0.9; opacity: 0; } }
  .pill-clear { position: absolute; right: 6px; top: 50%; translate: 0 -50%; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; color: var(--text-2); transition: background var(--t-fast), color var(--t-fast); }
  .pill-clear:hover { background: var(--surface-3); color: var(--text); }
  .more { display: grid; justify-items: center; gap: 10px; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; }
  section + section { margin-top: 30px; }
  h2 { font-size: 1.05rem; font-weight: 650; margin-bottom: 14px; display: flex; align-items: baseline; gap: 10px; }
  h2 a:hover { color: var(--accent); }
  h2 small { color: var(--text-3); font-size: 0.85rem; font-weight: 550; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 22px 16px; padding: 0; margin: 0; list-style: none; }
  .card { display: grid; gap: 6px; min-width: 0; }
  .cover { position: relative; display: block; aspect-ratio: 1; border-radius: var(--r); overflow: hidden; background: var(--surface-2); transition: transform var(--t) var(--ease-out); }
  .card:hover .cover { transform: translateY(-2px); }
  .card:active .cover { transform: scale(0.98); }
  .cover canvas, .cover img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .card small { color: var(--text-3); font-size: 0.8rem; margin-top: -4px; }
  .credit { margin-top: 30px; color: var(--text-3); font-size: 0.8rem; }
  .credit a { text-decoration: underline; }
  @media (max-width: 759px) { .cards { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 16px 12px; } }
  @media (prefers-reduced-motion: reduce) { .pill { animation: none; } }
</style>
