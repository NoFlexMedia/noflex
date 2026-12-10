<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import Play from "phosphor-svelte/lib/Play";
  import Radio from "phosphor-svelte/lib/Radio";
  import { MusicArtistAlbumsStore, MusicArtistPageStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch } from "$lib/graphql.js";
  import { ambientColor, pickImage } from "$lib/images.js";
  import { music, playMusic, startRadio } from "$lib/music/player.svelte.js";
  import { editionGroups, releaseSections } from "$music/browse";
  import { ambient } from "$lib/ui.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import State from "$components/State.svelte";
  import Cover from "./browse/Cover.svelte";
  import MusicCard from "./browse/MusicCard.svelte";
  import MusicRail from "./browse/MusicRail.svelte";
  import TrackList from "./browse/TrackList.svelte";
  import About from "./About.svelte";
  import DownloadButton from "./offline/DownloadButton.svelte";
  import TrackSkeleton from "$components/music/browse/TrackSkeleton.svelte";

  /** An artist's page (DESIGN.md Music). `work` is the title page's `WorkFull`. */
  let { work } = $props();

  const store = new MusicArtistPageStore();
  $effect(() => { fetchQuery(store, { id: work.id }); });
  let data = $derived($store.data?.work?.id === work.id ? $store.data : null);
  let top = $derived(data?.work?.topTracks ?? []);
  let appearsOn = $derived(data?.work?.appearsOn ?? []);
  let similar = $derived(data?.work?.similar ?? []);

  // Every release, a page at a time, since they're grouped by type.
  const albumStore = new MusicArtistAlbumsStore();
  $effect(() => { fetchQuery(albumStore, { id: work.id }); });
  let albumsHere = $derived($albumStore.variables?.id === work.id);
  let albums = $derived(albumsHere ? $albumStore.data?.works.edges.map((edge) => edge.node) ?? [] : []);
  $effect(() => { if (albumsHere && $albumStore.pageInfo.hasNextPage && !$albumStore.fetching) nextPage(albumStore).catch(() => {}); });
  // A release's editions show once, the earliest standing for them.
  let groups = $derived(editionGroups(albums));
  let versions = $derived(new Map(groups.map((group) => [group.album.id, group.versions.length])));
  let sections = $derived(releaseSections(groups.map((group) => group.album)));
  let releases = $derived(groups.length);

  // Five top tracks, the rest a tap away.
  let allTop = $state(false);
  let shownTop = $derived(allTop ? top : top.slice(0, 5));
  let busy = $derived(music.preparing === work.id);

  let portrait = $derived(pickImage(work.images, "photo"));
  $effect(() => {
    if (!portrait) { ambient.color = null; return; }
    let stale = false;
    ambientColor(portrait).then((color) => { if (!stale) ambient.color = color; });
    return () => { stale = true; ambient.color = null; };
  });

  let menuButton = $state();
  const menu = () => openWorkMenu({ work, heading: work.title, line: "Artist", key: null, card: null, anchor: menuButton, returnTo: menuButton, sheet: false });
</script>

<div class="page artist">
  <header class="head">
    <div class="portrait" data-morph="title"><Cover {work} width={260} eager round /></div>
    <div class="info">
      <p class="eyebrow">Artist</p>
      <h1>{work.title}</h1>
      {#if data}<p class="facts">{releases} {releases === 1 ? "release" : "releases"}{#if appearsOn.length}{` · on ${appearsOn.length} more`}{/if}</p>{/if}
      <div class="actions">
        <button class="btn primary lg" disabled={busy} onclick={() => playMusic({ artist: work.id })}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={19} weight="fill" />{/if}Play</button>
        <button class="btn lg" onclick={() => startRadio({ kind: "ARTIST", seed: work.id })}><Radio size={19} />Radio</button>
        <DownloadButton {work} />
        <button class="icon-btn glass" bind:this={menuButton} aria-label="More for {work.title}" aria-haspopup="menu" onclick={menu}><DotsThree size={22} weight="bold" /></button>
      </div>
    </div>
  </header>

  {#if work.overview}<About text={work.overview} label="About {work.title}" source={data?.work?.overviewSource} />{/if}

  {#if failure($store) && !data}
    <State kind="error" title="This artist’s music didn’t load" message={failure($store)} action={() => refetch(store)} compact />
  {:else if !data}
    <div aria-busy="true"><TrackSkeleton count={5} art /></div>
  {:else}
    {#if top.length}
      <section>
        <h2>Top tracks</h2>
        <TrackList tracks={shownTop} art artists={false} onplay={(track) => playMusic({ works: top.map((item) => item.id) }, { startWorkId: track.id })} label="Top tracks" />
        {#if top.length > 5}<button class="btn ghost sm toggle" onclick={() => (allTop = !allTop)}>{allTop ? "Show fewer" : `Show all ${top.length}`}</button>{/if}
      </section>
    {/if}
    {#each sections as section (section.key)}
      <section>
        <h2>{section.title}</h2>
        <div class="music-grid stagger">{#each section.albums as album, index (album.id)}<div style:--i={index}><MusicCard work={album} key="{section.key}:{album.id}" meta={[album.year, album.musicAlbum?.compilation ? "Various artists" : null, (versions.get(album.id) ?? 1) > 1 ? `${versions.get(album.id)} versions` : null].filter(Boolean).join(" · ")} /></div>{/each}</div>
      </section>
    {/each}
    {#if !top.length && !sections.length}<State title="Nothing of theirs here yet" message="Their own albums show here once they’re in a music library." compact />{/if}
    {#if appearsOn.length}<section><MusicRail title="Appears on" items={appearsOn} /></section>{/if}
    {#if similar.length}<section><MusicRail title="Similar artists" items={similar} /></section>{/if}
  {/if}
</div>

<style>
  .head { display: flex; align-items: flex-end; gap: clamp(20px, 3.4vw, 44px); flex-wrap: wrap; margin-bottom: 30px; }
  .portrait { width: clamp(160px, 20vw, 240px); flex: none; border-radius: 50%; box-shadow: 0 40px 80px -30px rgb(0 0 0 / 0.95); }
  .info { display: grid; gap: 6px; min-width: 0; flex: 1 1 300px; }
  h1 { font-size: clamp(2.1rem, 5vw, 4rem); font-weight: 780; letter-spacing: -0.04em; line-height: 1; overflow-wrap: anywhere; text-wrap: balance; }
  .facts { color: var(--text-2); font-size: 0.92rem; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 12px; }
  section { margin-top: 40px; min-width: 0; }
  h2 { font-size: 1.18rem; margin-bottom: 14px; }
  .toggle { margin: 8px 0 0 8px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
  @media (max-width: 599px) {
    .head { justify-content: center; text-align: center; }
    .info { justify-items: center; }
    .actions { justify-content: center; }
  }
</style>
