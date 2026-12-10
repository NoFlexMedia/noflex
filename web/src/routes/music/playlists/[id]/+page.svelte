<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import ArrowsDownUp from "phosphor-svelte/lib/ArrowsDownUp";
  import Copy from "phosphor-svelte/lib/Copy";
  import Export from "phosphor-svelte/lib/Export";
  import ShareNetwork from "phosphor-svelte/lib/ShareNetwork";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Play from "phosphor-svelte/lib/Play";
  import Playlist from "phosphor-svelte/lib/Playlist";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import Sliders from "phosphor-svelte/lib/SlidersHorizontal";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import Trash from "phosphor-svelte/lib/Trash";
  import { DeleteMusicPlaylistStore, RenameMusicPlaylistStore } from "$houdini";
  import { inview } from "$lib/actions/index.js";
  import { failure, nextPage, refetch, request } from "$lib/graphql.js";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import MusicCard from "$components/music/browse/MusicCard.svelte";
  import PlaylistArt from "$components/music/browse/PlaylistArt.svelte";
  import PlaylistShare from "$components/music/browse/PlaylistShare.svelte";
  import PlaylistEditor from "$components/music/browse/PlaylistEditor.svelte";
  import SmartPlaylistEditor from "$components/music/browse/SmartPlaylistEditor.svelte";
  import { changedSince, copyPlaylist, exportPlaylistFile, setPlaylistWorks, unsharePlaylist, whose } from "$lib/music/playlists.js";
  import TrackList from "$components/music/browse/TrackList.svelte";
  import DownloadButton from "$components/music/offline/DownloadButton.svelte";
  import OfflinePage from "$components/music/offline/OfflinePage.svelte";
  import { keptList } from "$lib/music/offline/actions.svelte.js";
  import { offline } from "$lib/music/offline/offline.svelte.js";
  import { page } from "$app/state";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  let { data: route } = $props();
  let store = $derived(route.playlist);
  let playlist = $derived($store.data?.playlist);
  let works = $derived(playlist?.items.edges.map((edge) => edge.node.work).filter(Boolean) ?? []);
  let tracks = $derived(works.filter((work) => work.kind === "TRACK"));
  // An ordinary playlist may hold albums and artists too, which stand for their tracks.
  let others = $derived(works.filter((work) => work.kind !== "TRACK"));
  // What the viewer may do (DESIGN.md Music, Playlists can be shared): its owner
  // everything, someone it's shared with to edit its entries, to listen neither.
  let mine = $derived(playlist?.access === "OWNER");
  let editable = $derived(mine || playlist?.access === "EDIT");
  let theirs = $derived(!!playlist && !mine);
  let busy = $derived(!!playlist && music.preparing === playlist.id);
  // A kept station or mix has no page on the server; a kept playlist opens from the device while it's away.
  let kept = $derived(keptList(decodeURIComponent(page.params.id)));
  let local = $derived(kept && (offline.away || kept.kind !== "playlist") ? kept : null);

  let more = $state(false);
  async function loadMore() {
    if (!$store.pageInfo?.hasNextPage || more || $store.fetching) return;
    more = true;
    await attempt(() => nextPage(store));
    more = false;
  }

  const play = (options = {}) => playMusic({ playlist: playlist.id }, options);

  let editing = $state(false);
  let renaming = $state(false);
  let title = $state("");
  async function rename(event) {
    event.preventDefault();
    if (!title.trim()) return;
    if (await attempt(() => request(new RenameMusicPlaylistStore(), { id: playlist.id, title: title.trim() }))) renaming = false;
  }
  // Putting it in order: every entry is read first, since the order is saved whole.
  let arranging = $state(false);
  let reading = $state(false);
  let saving = $state(false);
  async function arrange() {
    reading = true;
    const read = await attempt(async () => {
      while ($store.pageInfo?.hasNextPage) await nextPage(store);
      return true;
    });
    reading = false;
    if (read) arranging = true;
  }
  // The order is saved against the version it was read at: someone else's change
  // since is never overwritten. The list is read again and the editor stays open on it.
  let draft = $state(0);
  async function saveOrder(ids) {
    saving = true;
    try {
      await setPlaylistWorks(playlist.id, ids, playlist.version);
      await refetch(store);
      arranging = false;
      toast("Playlist saved", "success");
    } catch (cause) {
      if (changedSince(cause)) {
        await attempt(async () => {
          await refetch(store);
          while ($store.pageInfo?.hasNextPage) await nextPage(store);
        });
        draft++;
        toast("Someone else changed this playlist just now. Here it is as it is now: make your changes again.", "error");
      } else toast(cause instanceof Error ? cause.message : String(cause), "error");
    } finally {
      saving = false;
    }
  }

  let sharing = $state(false);
  let copying = $state(false);
  async function saveCopy() {
    copying = true;
    const id = await attempt(() => copyPlaylist(playlist.id));
    copying = false;
    if (id) toast(`Saved a copy of “${playlist.title}” to your playlists`, "success", { label: "View", run: () => goto(`/music/playlists/${id}`) });
  }
  async function leave() {
    if (!(await confirmAction({ title: `Remove “${playlist.title}” from your playlists?`, message: `It stays ${whose(playlist)}; you stop seeing it unless they share it again.`, confirmLabel: "Remove", danger: true }))) return;
    if ((await attempt(() => unsharePlaylist(playlist.id, app.viewer.id), "Removed from your playlists")) !== null) goto("/music/playlists");
  }

  // An M3U8 of its tracks, for another player reading the same disks.
  let exporting = $state(false);
  async function exportFile() {
    exporting = true;
    await attempt(() => exportPlaylistFile(playlist.id, playlist.title));
    exporting = false;
  }

  async function remove() {
    if (!(await confirmAction({ title: `Delete “${playlist.title}”?`, message: "The playlist goes; its music stays in the library.", confirmLabel: "Delete", danger: true }))) return;
    if (await attempt(() => request(new DeleteMusicPlaylistStore(), { id: playlist.id }), "Playlist deleted")) goto("/music/playlists");
  }
</script>

<svelte:head><title>{playlist?.title ?? local?.title ?? "Playlist"} · Music · NoFlex</title></svelte:head>

{#if local}
  <OfflinePage list={local} />
{:else if failure($store) && !playlist}
  <State kind="error" title="This playlist didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if $store.fetching && !playlist}
  <div class="head" aria-hidden="true"><div class="skeleton art"></div><div class="skeleton line"></div></div>
{:else if !playlist}
  <State icon={Playlist} title="This playlist isn’t here" message="It may have been deleted."><a class="btn sm" href="/music/playlists">All playlists</a></State>
{:else}
  <header class="head">
    <div class="art"><PlaylistArt {playlist} width={240} icon={48} /></div>
    <div class="info">
      <p class="eyebrow">{#if playlist.smart}<Sparkle size={12} weight="fill" /> Smart playlist{:else}Playlist{/if}</p>
      <h1>{playlist.title}</h1>
      {#if theirs && playlist.owner}<p class="whose">{whose(playlist)}, shared with you {playlist.access === "EDIT" ? "to edit" : "to listen to"}</p>{/if}
      {#if playlist.overview}<p class="overview">{playlist.overview}</p>{/if}
      <p class="count">
        {tracks.length}{$store.pageInfo?.hasNextPage ? "+" : ""} {tracks.length === 1 ? "track" : "tracks"}
        {#if mine && playlist.shares.length}· <button class="shared-with" onclick={() => (sharing = true)}>Shared with {playlist.shares.length === 1 ? playlist.shares[0].person.name : `${playlist.shares.length} people`}</button>{/if}
      </p>
      <div class="actions">
        <button class="btn primary" disabled={!works.length || busy} onclick={() => play()}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={18} weight="fill" />{/if}Play</button>
        <button class="btn" disabled={!works.length || busy} onclick={() => play({ shuffle: true })}><Shuffle size={18} />Shuffle</button>
        <DownloadButton playlist={{ id: playlist.id, title: playlist.title, smart: playlist.smart }} />
        {#if mine && playlist.smart}<button class="btn ghost" onclick={() => (editing = true)}><Sliders size={18} />Edit rules</button>
        {:else if editable && !playlist.smart && works.length}<button class="btn ghost" onclick={arrange} disabled={arranging || reading} aria-pressed={arranging}>{#if reading}<span class="spinner sm"></span>{:else}<ArrowsDownUp size={18} />{/if}Edit list</button>{/if}
        {#if mine}
          <button class="btn ghost" onclick={() => (sharing = true)}><ShareNetwork size={18} />Share</button>
          <button class="icon-btn" aria-label="Rename" title="Rename" onclick={() => { title = playlist.title; renaming = true; }}><PencilSimple size={19} /></button>
          <button class="icon-btn" aria-label="Export as M3U8" title="Export as M3U8" onclick={exportFile} disabled={exporting || !works.length}>{#if exporting}<span class="spinner sm"></span>{:else}<Export size={19} />{/if}</button>
          <button class="icon-btn" aria-label="Delete playlist" title="Delete playlist" onclick={remove}><Trash size={19} /></button>
        {:else}
          <button class="btn ghost" onclick={saveCopy} disabled={copying}>{#if copying}<span class="spinner sm"></span>{:else}<Copy size={18} />{/if}Save a copy</button>
          <button class="icon-btn" aria-label="Export as M3U8" title="Export as M3U8" onclick={exportFile} disabled={exporting || !works.length}>{#if exporting}<span class="spinner sm"></span>{:else}<Export size={19} />{/if}</button>
          <button class="icon-btn" aria-label="Remove from my playlists" title="Remove from my playlists" onclick={leave}><SignOut size={19} /></button>
        {/if}
      </div>
    </div>
  </header>

  {#if !works.length}
    <State icon={playlist.smart ? Sparkle : Playlist} title={playlist.smart ? "Nothing matches yet" : "Nothing in it yet"} message={playlist.smart ? "Loosen a rule, or let the library grow: it’s found afresh each time." : "Add tracks, albums and artists to it from their menus."}>
      {#if playlist.smart && mine}<button class="btn sm" onclick={() => (editing = true)}>Edit rules</button>{/if}
    </State>
  {:else if arranging}
    {#key draft}<PlaylistEditor {works} {saving} onsave={saveOrder} oncancel={() => (arranging = false)} />{/key}
  {:else}
    {#if tracks.length}<TrackList {tracks} art onplay={(track) => play({ startWorkId: track.id })} label="Tracks in {playlist.title}" />{/if}
    {#if others.length}
      <section class="others"><h2>Albums and artists</h2><div class="music-grid">{#each others as work (work.id)}<MusicCard {work} key="playlist:{work.id}" />{/each}</div></section>
    {/if}
    {#if $store.pageInfo?.hasNextPage}
      {#key works.length}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner"></span>{/if}</div>{/key}
    {/if}
  {/if}

  {#if playlist.smart && mine}<SmartPlaylistEditor bind:open={editing} {playlist} onsaved={() => refetch(store)} />{/if}
  {#if mine}<PlaylistShare bind:open={sharing} {playlist} onchanged={() => refetch(store)} />{/if}
  <Dialog bind:open={renaming} title="Rename playlist" width={440}>
    <form id="rename-playlist" onsubmit={rename}><span class="with-voice"><input class="input wide" bind:value={title} aria-label="Name" maxlength="120" required /><VoiceButton bind:value={title} label="Name" /></span></form>
    {#snippet footer()}
      <button class="btn ghost" type="button" onclick={() => (renaming = false)}>Cancel</button>
      <button class="btn primary" type="submit" form="rename-playlist" disabled={!title.trim()}>Rename</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .head { display: flex; align-items: flex-end; gap: clamp(18px, 3vw, 36px); margin-bottom: 30px; flex-wrap: wrap; }
  .art { display: grid; width: clamp(150px, 20vw, 232px); aspect-ratio: 1; border-radius: var(--r-l); overflow: hidden; background: var(--surface-2); box-shadow: var(--shadow-2); flex: none; }
  .whose { color: var(--text-2); font-weight: 600; }
  .shared-with { color: inherit; text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
  .shared-with:hover { color: var(--text-2); }
  .line { height: 32px; width: 240px; border-radius: 8px; }
  .info { display: grid; gap: 6px; min-width: 0; flex: 1 1 280px; }
  .eyebrow { display: inline-flex; align-items: center; gap: 5px; }
  h1 { font-size: clamp(1.8rem, 3.4vw, 2.8rem); letter-spacing: -0.03em; line-height: 1.1; overflow-wrap: anywhere; }
  .overview { color: var(--text-2); }
  .count { color: var(--text-3); font-size: 0.88rem; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 10px; }
  .others { margin-top: 36px; }
  .others h2 { font-size: 1.16rem; margin-bottom: 14px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: 20px 16px; }
  .sentinel { display: grid; place-items: center; height: 120px; }
  .wide { width: 100%; }
</style>
