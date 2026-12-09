<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- An album, an artist or a kept playlist or station while the server is
     away: what's on this device of it, laid out as its page online is, and
     played from here. -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import { runtime } from "$format";
  import { playKept } from "$lib/music/offline/actions.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import { albumCard, artistCard, tracksOf } from "$lib/music/offline/plan.js";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import Cover from "$components/music/browse/Cover.svelte";
  import MusicCard from "$components/music/browse/MusicCard.svelte";
  import TrackList from "$components/music/browse/TrackList.svelte";
  import DownloadButton from "./DownloadButton.svelte";

  /** One of `album` (an `OfflineAlbum`), `artist` (an `OfflineArtist`) or `list` (a kept playlist, station or mix). */
  let { album = null, artist = null, list = null } = $props();

  let work = $derived(album ? albumCard(album) : artist ? artistCard(artist) : null);
  let stored = $derived(album ? album.tracks : artist ? artist.albums.flatMap((each) => each.tracks) : tracksOf(offline.library, list));
  let rows = $derived(stored.map((track) => offline.row(track)));
  let title = $derived(album?.title ?? artist?.name ?? list?.title ?? "");
  let key = $derived(work?.id ?? list?.key);
  let busy = $derived(music.preparing === key);
  let total = $derived(rows.reduce((sum, row) => sum + (row.runtimeMs ?? 0), 0));
  let facts = $derived([album?.year, `${rows.length} ${rows.length === 1 ? "track" : "tracks"} on this device`, runtime(total)].filter(Boolean));

  function play(options = {}) {
    if (list) return playKept(list, { ...options, key });
    return playMusic(album ? { album: album.id } : { artist: artist.id }, { ...options, key });
  }
</script>

<div class="page kept">
  <header class="head">
    <div class="cover" class:round={!!artist}>
      {#if work}<Cover {work} width={300} eager round={!!artist} />{:else if rows[0]}<Cover work={rows[0]} width={300} eager round={false} />{/if}
    </div>
    <div class="info">
      <p class="eyebrow">{album ? "Album" : artist ? "Artist" : list.subtitle} · On this device</p>
      <h1>{title}</h1>
      {#if album?.artist}<p class="byline">{#if album.artistId}<a href="/works/{album.artistId}">{album.artist}</a>{:else}{album.artist}{/if}</p>{/if}
      <p class="facts">{facts.join(" · ")}</p>
      <div class="actions">
        <button class="btn primary lg" disabled={!rows.length || busy} onclick={() => play()}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={19} weight="fill" />{/if}Play</button>
        <button class="btn lg" disabled={!rows.length || busy} onclick={() => play({ shuffle: true })}><Shuffle size={19} />Shuffle</button>
        {#if list?.kind === "playlist"}<DownloadButton playlist={{ id: list.id, title: list.title, smart: list.smart }} />{:else if !list && work}<DownloadButton {work} />{/if}
      </div>
    </div>
  </header>

  {#if artist}
    <div class="music-grid">{#each artist.albums as each (each.id)}<MusicCard work={albumCard(each)} key="kept:{each.id}" meta={[each.year, `${each.tracks.length} ${each.tracks.length === 1 ? "track" : "tracks"}`].filter(Boolean).join(" · ")} />{/each}</div>
  {:else}
    <TrackList tracks={rows} numbered={!!album} art={!album} onplay={(track) => play({ startWorkId: track.id })} label="Tracks in {title}" />
  {/if}
</div>

<style>
  .head { display: flex; align-items: flex-end; gap: clamp(20px, 3.4vw, 44px); flex-wrap: wrap; margin-bottom: 32px; }
  .cover { width: clamp(170px, 22vw, 280px); flex: none; border-radius: var(--r-l); box-shadow: 0 40px 80px -30px rgb(0 0 0 / 0.95); }
  .cover :global(.art) { border-radius: var(--r-l); }
  .cover.round, .cover.round :global(.art) { border-radius: 50%; }
  .info { display: grid; gap: 6px; min-width: 0; flex: 1 1 300px; }
  h1 { font-size: clamp(1.9rem, 4vw, 3.2rem); font-weight: 760; letter-spacing: -0.035em; line-height: 1.05; overflow-wrap: anywhere; text-wrap: balance; }
  .byline { font-size: 1.08rem; font-weight: 600; }
  .byline a:hover { text-decoration: underline; text-underline-offset: 4px; }
  .facts { color: var(--text-2); font-size: 0.92rem; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 12px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
  @media (max-width: 599px) {
    .head { justify-content: center; text-align: center; }
    .info { justify-items: center; }
    .actions { justify-content: center; }
  }
</style>
