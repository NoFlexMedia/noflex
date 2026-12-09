<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Music's tabs as what's kept on this device lays them out (DESIGN.md
     Music: the Downloaded filter, and all Music shows with the server away),
     searched by title, artist and album right here, since the server that
     answers the top bar's search may not be there. -->
<script module>
  /** What's typed, kept as the tabs change. */
  const search = $state({ text: "" });
</script>

<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import CloudSlash from "phosphor-svelte/lib/CloudSlash";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import { bytes } from "$lib/format.js";
  import { listCard, listHref, playKept } from "$lib/music/offline/actions.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import { albumCard, artistCard, searchLibrary } from "$lib/music/offline/plan.js";
  import { playMusic } from "$lib/music/player.svelte.js";
  import State from "$components/State.svelte";
  import MusicCard from "$components/music/browse/MusicCard.svelte";
  import PlaylistCard from "$components/music/browse/PlaylistCard.svelte";
  import TrackList from "$components/music/browse/TrackList.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /** `home`, `artists`, `albums`, `tracks` or `playlists`. */
  let { tab = "home" } = $props();

  let found = $derived(searchLibrary(offline.library, search.text));
  let searching = $derived(!!search.text.trim());
  let rows = $derived(found.tracks.map((track) => offline.row(track)));
  let albums = $derived(found.albums.map(albumCard));
  let artists = $derived(found.artists.map(artistCard));
  let empty = $derived(!offline.library.tracks.length);

  // How the downloads are coming along, across everything kept.
  let pending = $derived(Object.values(offline.tracks).filter((track) => track.state === "queued").length);
  let failed = $derived(Object.values(offline.tracks).filter((track) => track.state === "failed").length);
  let arriving = $derived(Object.values(offline.fetching).reduce((sum, each) => sum + each.received, 0));

  const playRows = (track) => playMusic({ works: rows.map((row) => row.id) }, { startWorkId: track.id });
</script>

<div class="offline">
  <div class="bar">
    {#if offline.away}<p class="status"><CloudSlash size={18} />Your server can’t be reached. This is what’s on this device.</p>{/if}
    {#if pending && !offline.away}<p class="status"><DownloadSimple size={18} />Downloading {pending} {pending === 1 ? "track" : "tracks"}{#if arriving} · {bytes(arriving)}{/if}</p>{/if}
    {#if failed}<p class="status">{failed} {failed === 1 ? "track" : "tracks"} didn’t download{#if !offline.away}<button class="btn ghost sm" onclick={() => offline.retry()}><ArrowClockwise size={16} />Try again</button>{/if}</p>{/if}
    {#if !empty}
      <label class="find">
        <MagnifyingGlass size={18} />
        <input type="search" bind:value={search.text} placeholder="Search downloads" aria-label="Search downloaded music" />
        <VoiceButton bind:value={search.text} label="Search downloads" />
      </label>
    {/if}
  </div>

  {#if empty}
    <State icon={DownloadSimple} title={offline.any ? "Downloads are on their way" : "Nothing downloaded yet"} message={offline.any ? "They show here as each track arrives." : "Download albums, artists and playlists from their pages or menus, and they play here without your server."} />
  {:else if searching && !found.tracks.length && !found.albums.length && !found.artists.length && !found.lists.length}
    <State icon={MagnifyingGlass} title="Nothing here matches" message="Only what’s downloaded is searched." compact />
  {:else}
    {#if (tab === "tracks" || (tab === "home" && searching)) && rows.length}
      <section>{#if tab === "home"}<h2>Tracks</h2>{/if}<TrackList tracks={rows} art onplay={playRows} label="Downloaded tracks" /></section>
    {/if}
    {#if (tab === "home" || tab === "albums") && albums.length}
      <section>{#if tab === "home"}<h2>Albums</h2>{/if}<div class="music-grid">{#each albums as work (work.id)}<MusicCard {work} key="kept:{work.id}" />{/each}</div></section>
    {/if}
    {#if (tab === "artists" || (tab === "home" && searching)) && artists.length}
      <section>{#if tab === "home"}<h2>Artists</h2>{/if}<div class="music-grid">{#each artists as work (work.id)}<MusicCard {work} key="kept:{work.id}" meta={`${found.artists.find((artist) => (artist.id ?? `name:${artist.name}`) === work.id)?.albums.length ?? 0} on this device`} />{/each}</div></section>
    {/if}
    {#if (tab === "home" || tab === "playlists") && found.lists.length}
      <section>{#if tab === "home"}<h2>Playlists and stations</h2>{/if}<div class="music-grid">{#each found.lists as source (source.key)}<PlaylistCard playlist={listCard(source)} href={listHref(source)} kind={source.subtitle} onplay={() => playKept(source)} />{/each}</div></section>
    {/if}
    {#if tab !== "home" && !(tab === "tracks" ? rows.length : tab === "albums" ? albums.length : tab === "artists" ? artists.length : found.lists.length)}
      <State icon={DownloadSimple} title="None downloaded" message={tab === "playlists" ? "Download a playlist, or a station from Now playing, to have it here." : "Download albums and artists to have them here."} compact />
    {/if}
  {/if}
</div>

<style>
  .offline { display: grid; gap: 30px; min-width: 0; }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px 22px; }
  .status { display: inline-flex; align-items: center; gap: 8px; color: var(--text-2); font-size: 0.9rem; }
  .find { display: flex; align-items: center; gap: 8px; margin-left: auto; min-width: min(280px, 100%); padding: 0 12px; height: 38px; border-radius: var(--r-s); background: var(--surface-2); color: var(--text-3); }
  .find input { flex: 1; min-width: 0; background: none; border: 0; outline: none; color: var(--text); font: inherit; }
  .find:focus-within { box-shadow: 0 0 0 2px var(--focus); }
  section { min-width: 0; }
  h2 { font-size: 1.16rem; margin-bottom: 14px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
</style>
