<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import Playlist from "phosphor-svelte/lib/Playlist";
  import Plus from "phosphor-svelte/lib/Plus";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import { CreateMusicPlaylistStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import PlaylistCard from "$components/music/browse/PlaylistCard.svelte";
  import SmartPlaylistEditor from "$components/music/browse/SmartPlaylistEditor.svelte";
  import SquareSkeleton from "$components/music/browse/SquareSkeleton.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  let { data: route } = $props();
  let store = $derived(route.playlists);
  let playlists = $derived($store.data?.playlists.edges.map((edge) => edge.node) ?? []);
  let smart = $derived(playlists.filter((playlist) => playlist.smart));
  let chosen = $derived(playlists.filter((playlist) => !playlist.smart));
  // Others' playlists shared with the viewer, after their own, each card saying whose.
  let sharedStore = $derived(route.shared);
  let shared = $derived($sharedStore.data?.sharedPlaylists.edges.map((edge) => edge.node) ?? []);

  let smartOpen = $state(false);
  let newOpen = $state(false);
  let title = $state("");
  async function create(event) {
    event.preventDefault();
    if (!title.trim()) return;
    const made = await attempt(() => request(new CreateMusicPlaylistStore(), { title: title.trim(), overview: null }));
    if (!made) return;
    newOpen = false;
    title = "";
    goto(`/music/playlists/${made.createPlaylist.id}`);
  }
</script>

<svelte:head><title>Playlists · Music · NoFlex</title></svelte:head>

<div class="bar">
  <button class="btn primary sm" onclick={() => (smartOpen = true)}><Sparkle size={16} />New smart playlist</button>
  <button class="btn sm" onclick={() => (newOpen = true)}><Plus size={16} />New playlist</button>
</div>

{#snippet grid(list)}
  <div class="music-grid stagger">{#each list as playlist, index (playlist.id)}<div style:--i={index % 24}><PlaylistCard {playlist} /></div>{/each}</div>
{/snippet}

{#if failure($store) && !playlists.length && !shared.length}
  <State kind="error" title="Playlists didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if $store.fetching && !$store.data}
  <div class="music-grid" aria-busy="true"><SquareSkeleton count={8} /></div>
{:else if !playlists.length && !shared.length}
  <State icon={Playlist} title="No playlists yet" message="Make a smart playlist from rules, like everything ambient you’ve played lately, or a playlist you fill from any track’s menu." />
{:else}
  {#if smart.length}<section><h2>Smart playlists</h2>{@render grid(smart)}</section>{/if}
  {#if chosen.length}<section><h2>Playlists</h2>{@render grid(chosen)}</section>{/if}
  {#if shared.length}<section><h2>Shared with you</h2>{@render grid(shared)}</section>{/if}
{/if}

<SmartPlaylistEditor bind:open={smartOpen} />

<Dialog bind:open={newOpen} title="New playlist" description="Add tracks, albums and artists to it from their menus." width={440}>
  <form id="new-playlist" onsubmit={create}><span class="with-voice"><input class="input wide" bind:value={title} placeholder="Name" aria-label="Name" maxlength="120" required /><VoiceButton bind:value={title} label="Name" /></span></form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (newOpen = false)}>Cancel</button>
    <button class="btn primary" type="submit" form="new-playlist" disabled={!title.trim()}>Make playlist</button>
  {/snippet}
</Dialog>

<style>
  .bar { display: flex; gap: 10px; flex-wrap: wrap; margin-bottom: 22px; }
  section + section { margin-top: 36px; }
  h2 { font-size: 1.16rem; margin-bottom: 14px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
  .wide { width: 100%; }
</style>
