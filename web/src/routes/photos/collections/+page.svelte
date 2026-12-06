<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import { PhotoAlbumsStore, PhotoPeopleStore, PhotoPlacesStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { PLACES, SETTINGS_HREF } from "$lib/photos/nav.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import AlbumCard from "$components/photos/AlbumCard.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";
  import Tip from "$components/ui/Tip.svelte";

  /**
   * Everything in Photos besides the timeline, as Google Photos' Collections
   * lays it out: who's in your photos, where they were taken, albums, then
   * favorites and sharing, then the utilities. A phone reaches every place
   * from here; the sidebar lists them on a wider screen.
   */

  const place = (href) => PLACES.find((each) => each.href === href);
  const [people, places, albums, sharing, favorites] = ["/photos/people", "/photos/places", "/photos/albums", "/photos/sharing", "/photos/favorites"].map(place);
  const UTILITIES = [
    { ...place("/photos/archive"), note: "Kept out of the timeline" },
    { ...place("/photos/locked"), note: "Behind a passphrase only you know" },
    { ...place("/photos/trash"), note: "Deleted for good after 30 days" },
    { ...place("/photos/duplicates"), note: "The same photo twice, or nearly" },
  ];
  const STRIP = 12;

  let own = $derived(!!app.photos.libraryId);
  let faces = $state(null);
  let cities = $state(null);
  let albumList = $state(null);

  $effect(() => {
    if (!own) return;
    request(new PhotoPeopleStore(), {}, { policy: "CacheOrNetwork" })
      .then((data) => {
        // Named ones first, then whoever's in the most photos.
        const shown = [...data.people, ...data.pets].filter((cluster) => !cluster.hidden);
        faces = shown.sort((a, b) => Number(!!b.name) - Number(!!a.name) || b.assetCount - a.assetCount).slice(0, STRIP);
      })
      .catch(() => (faces = []));
    request(new PhotoPlacesStore(), {}, { policy: "CacheOrNetwork" })
      .then((data) => (cities = data.photoPlaces.filter((each) => each.level === 2).sort((a, b) => b.assetCount - a.assetCount).slice(0, 8)))
      .catch(() => (cities = []));
  });
  $effect(() => {
    request(new PhotoAlbumsStore(), {}, { policy: "CacheOrNetwork" })
      .then((data) => (albumList = [...data.photoAlbums].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).slice(0, 6)))
      .catch(() => (albumList = []));
  });
</script>

<svelte:head><title>Collections · Photos · NoFlex</title></svelte:head>

{#snippet heading(entry, count = null)}
  <h2><a href={entry.href}><span>{entry.label}</span>{#if count}<small>{count}</small>{/if}<CaretRight size={16} /></a></h2>
{/snippet}

<div class="page">
  <PhotosHeader title="Collections" subtitle={own ? "People, places, albums and everything else in your library" : "Albums and libraries others share with you"}>
    {#snippet actions()}
      <Tip text="Photos settings">
        {#snippet children(props)}<a {...props} class="icon-btn" href={SETTINGS_HREF} aria-label="Photos settings"><GearSix /></a>{/snippet}
      </Tip>
    {/snippet}
  </PhotosHeader>

  {#if own}
    <section>
      {@render heading(people)}
      {#if faces === null}
        <div class="strip" aria-busy="true">{#each Array(6) as _}<span class="skeleton face"></span>{/each}</div>
      {:else if faces.length}
        <ul class="strip faces stagger">
          {#each faces as cluster, index (cluster.id)}
            <li style:--i={index}>
              <a href="/photos/people/{cluster.id}">
                <FaceCover cover={cluster.cover} kind={cluster.kind} size={84} />
                <span class:unnamed={!cluster.name}>{cluster.name ?? (cluster.kind === "PET" ? "Pet" : "Add a name")}</span>
              </a>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="quiet">Faces and pets show up here once the server has read your photos.</p>
      {/if}
    </section>

    <section>
      {@render heading(places)}
      {#if cities === null}
        <div class="strip" aria-busy="true">{#each Array(4) as _}<span class="skeleton tile"></span>{/each}</div>
      {:else if cities.length}
        <ul class="strip tiles stagger">
          {#each cities as city, index (city.tagId)}
            <li style:--i={index}>
              <a class="tile" href="/photos/places/{city.tagId}">
                <span class="cover">
                  {#if city.cover?.thumbhash}<canvas use:thumbhash={city.cover.thumbhash} aria-hidden="true"></canvas>{/if}
                  {#if city.cover?.thumbUrl}<img src={mediaUrl(city.cover.thumbUrl)} alt="" loading="lazy" />{/if}
                  <span class="caption">{city.name}</span>
                </span>
              </a>
            </li>
          {/each}
        </ul>
      {:else}
        <p class="quiet">Photos that say where they were taken show up here by city.</p>
      {/if}
    </section>
  {/if}

  <section>
    {@render heading(albums)}
    {#if albumList === null}
      <div class="strip" aria-busy="true">{#each Array(4) as _}<span class="skeleton tile"></span>{/each}</div>
    {:else if albumList.length}
      <ul class="strip albums stagger">
        {#each albumList as album, index (album.id)}<li style:--i={index}><AlbumCard {album} /></li>{/each}
      </ul>
    {:else}
      <p class="quiet">{own ? "No albums yet. Gather photos for a trip or a person from the timeline." : "No albums yet. Ones shared with you show up here."}</p>
    {/if}
  </section>

  <div class="shortcuts">
    {#each own ? [favorites, sharing] : [sharing] as entry (entry.href)}
      <a class="shortcut" href={entry.href}><span class="panel-icon"><entry.icon size={20} /></span><strong>{entry.label}</strong><CaretRight size={16} /></a>
    {/each}
  </div>

  {#if own}
    <section>
      <h2 class="utilities">Utilities</h2>
      <ul class="rows">
        {#each UTILITIES as entry (entry.href)}
          <li>
            <a href={entry.href}>
              <span class="panel-icon"><entry.icon size={19} /></span>
              <span class="text"><strong>{entry.label}</strong><small>{entry.note}</small></span>
              <CaretRight size={16} />
            </a>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</div>

<style>
  section { margin-bottom: 34px; }
  h2 { margin-bottom: 14px; font-size: 1.15rem; }
  h2 a { display: inline-flex; align-items: center; gap: 8px; transition: color var(--t); }
  h2 a:hover { color: var(--accent); }
  h2 small { color: var(--text-3); font-size: 0.85rem; font-weight: 550; }
  h2 a :global(svg) { color: var(--text-3); transition: transform var(--t) var(--ease-out); }
  h2 a:hover :global(svg) { transform: translateX(2px); color: var(--accent); }
  .quiet { color: var(--text-3); font-size: 0.9rem; }
  /* One row each, scrolling sideways when it doesn't fit, as Google Photos' strips do. */
  .strip { display: grid; grid-auto-flow: column; justify-content: start; gap: 14px; margin: 0 calc(var(--gutter) * -1); padding: 2px var(--gutter) 8px; overflow-x: auto; list-style: none; scrollbar-width: none; scroll-snap-type: x proximity; scroll-padding-inline: var(--gutter); }
  .strip > li { scroll-snap-align: start; }
  .faces { grid-auto-columns: 96px; }
  .faces a { display: grid; justify-items: center; gap: 8px; text-align: center; }
  .faces a > span { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 0.86rem; font-weight: 600; }
  .faces a > span.unnamed { color: var(--text-3); font-weight: 550; }
  .faces a :global(.cover) { transition: transform var(--t) var(--ease-out); }
  .faces a:hover :global(.cover) { transform: translateY(-2px); }
  .tiles, .albums { grid-auto-columns: clamp(150px, 18vw, 210px); }
  .tile { display: block; }
  .tile .cover { position: relative; display: block; aspect-ratio: 1; border-radius: var(--r-l); overflow: hidden; background: var(--surface-2); }
  .tile canvas, .tile img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; transition: transform var(--t) var(--ease-out); }
  .tile:hover img { transform: scale(1.03); }
  .caption { position: absolute; inset: auto 0 0 0; padding: 28px 12px 10px; background: linear-gradient(transparent, rgb(0 0 0 / 0.7)); color: #fff; font-weight: 650; font-size: 0.92rem; }
  .skeleton.face { width: 84px; height: 84px; border-radius: 50%; }
  .skeleton.tile { width: clamp(150px, 18vw, 210px); aspect-ratio: 1; border-radius: var(--r-l); }
  .shortcuts { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 260px), 1fr)); gap: 12px; margin-bottom: 34px; }
  .shortcut { display: flex; align-items: center; gap: 14px; padding: 14px 16px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); transition: border-color var(--t), background var(--t); }
  .shortcut:hover { border-color: var(--line-strong); background: var(--surface-2); }
  .shortcut strong { flex: 1; font-weight: 600; }
  .shortcut > :global(svg:last-child), .rows a > :global(svg:last-child) { color: var(--text-3); }
  .utilities { margin-bottom: 10px; }
  .rows { display: grid; gap: 2px; margin: 0; padding: 0; list-style: none; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); overflow: hidden; }
  .rows li + li { border-top: 1px solid var(--line); }
  .rows a { display: flex; align-items: center; gap: 14px; padding: 12px 16px; transition: background var(--t); }
  .rows a:hover { background: var(--surface-2); }
  .text { flex: 1; display: grid; min-width: 0; }
  .text strong { font-weight: 600; font-size: 0.94rem; }
  .text small { color: var(--text-3); font-size: 0.82rem; }
</style>
