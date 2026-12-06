<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MapPin from "phosphor-svelte/lib/MapPin";
  import { failure, refetch } from "$lib/graphql.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { pushState, replaceState } from "$app/navigation";
  import { page } from "$app/state";
  import State from "$components/State.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import PlacesMap from "$components/photos/PlacesMap.svelte";
  import Viewer from "$components/photos/Viewer.svelte";

  let { data } = $props();
  let store = $derived(data.places);
  let result = $derived($store);
  let error = $derived(failure(result));
  let places = $derived(result.data?.photoPlaces ?? []);
  let mapStore = $derived(data.map);
  let mapData = $derived($mapStore.data);

  // A photo opened from the map steps through those under the same dot.
  let nearby = $state([]);
  let viewing = $derived(page.state.photo ?? null);
  function open(workId, ids) {
    nearby = ids.map((id) => ({ workId: id }));
    pushState("", { photo: workId });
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
    <div class="skeleton places" aria-busy="true"></div>
  {:else if !places.length}
    <State icon={MapPin} title="No places yet" message="Photos that say where they were taken show up here by city, region and country. Phones keep the place only when the camera app is allowed to use location." />
  {:else}
    {#if mapData?.photoMap && mapData.photoMapPoints.length}
      <PlacesMap map={mapData.photoMap} points={mapData.photoMapPoints} onopen={open} />
    {/if}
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
    <p class="credit">Place names from <a href="https://www.geonames.org" target="_blank" rel="noreferrer">GeoNames</a>, CC BY 4.0.</p>
  {/if}
</div>

{#if viewing}
  <Viewer assets={nearby} id={viewing} onclose={() => history.back()} onstep={(id) => replaceState("", { photo: id })} />
{/if}

<style>
  section { margin-bottom: 30px; }
  h2 { font-size: 1.2rem; margin-bottom: 12px; display: flex; align-items: baseline; gap: 10px; }
  h2 a:hover { color: var(--accent); }
  h2 small { color: var(--text-3); font-size: 0.85rem; font-weight: 550; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 14px; padding: 0; margin: 0; list-style: none; }
  .card { display: grid; gap: 4px; }
  .cover { position: relative; display: block; aspect-ratio: 4 / 3; border-radius: var(--r-lg); overflow: hidden; background: var(--surface-2); margin-bottom: 4px; }
  .cover canvas, .cover img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; transition: transform var(--t) var(--ease-out); }
  .card:hover .cover img { transform: scale(1.03); }
  strong { font-size: 0.95rem; }
  small { color: var(--text-3); font-size: 0.8rem; }
  .credit { color: var(--text-3); font-size: 0.8rem; }
  .credit a { text-decoration: underline; }
  .skeleton.places { height: 40vh; border-radius: 12px; }
  @media (max-width: 640px) { .cards { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; } }
</style>
