<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import Playlist from "phosphor-svelte/lib/Playlist";
  import FileArrowUp from "phosphor-svelte/lib/FileArrowUp";
  import Plus from "phosphor-svelte/lib/Plus";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import { CreateMusicPlaylistStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { importPlaylistFile } from "$lib/music/playlists.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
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

  // A playlist file from another player: everything matched opens the new
  // playlist; anything that didn't is listed, so the listener knows what's missing.
  let picker = $state();
  let importing = $state(false);
  let imported = $state(null);
  let importOpen = $state(false);
  async function importFile(event) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    importing = true;
    const result = await attempt(() => importPlaylistFile(file));
    importing = false;
    if (!result) return;
    await refetch(store);
    if (result.id && !result.unmatched) {
      toast(`Imported “${result.title}”: all ${result.matched} ${result.matched === 1 ? "track" : "tracks"}`, "success");
      goto(`/music/playlists/${result.id}`);
    } else {
      imported = result;
      importOpen = true;
    }
  }
</script>

<svelte:head><title>Playlists · Music · NoFlex</title></svelte:head>

<div class="bar">
  <button class="btn primary sm" onclick={() => (smartOpen = true)}><Sparkle size={16} />New smart playlist</button>
  <button class="btn sm" onclick={() => (newOpen = true)}><Plus size={16} />New playlist</button>
  <button class="btn ghost sm" onclick={() => picker.click()} disabled={importing}>{#if importing}<span class="spinner sm"></span>{:else}<FileArrowUp size={16} />{/if}Import</button>
  <input class="picker" type="file" accept=".m3u,.m3u8,audio/x-mpegurl,audio/mpegurl,application/vnd.apple.mpegurl" bind:this={picker} onchange={importFile} tabindex="-1" aria-hidden="true" />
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

<Dialog bind:open={importOpen} title={imported?.id ? `Imported “${imported.title}”` : "Nothing matched"} description={imported?.id ? `${imported.matched} of ${imported.matched + imported.unmatched} entries matched tracks in the library. These didn’t:` : "None of the file’s entries matched a track in the library you can play:"} width={560}>
  {#if imported}
    <ul class="misses mono">{#each imported.unmatchedEntries as line, index (index)}<li>{line}</li>{/each}</ul>
    {#if imported.unmatched > imported.unmatchedEntries.length}<p class="more-misses">and {imported.unmatched - imported.unmatchedEntries.length} more</p>{/if}
  {/if}
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (importOpen = false)}>Close</button>
    {#if imported?.id}<button class="btn primary" type="button" onclick={() => { importOpen = false; goto(`/music/playlists/${imported.id}`); }}>Open playlist</button>{/if}
  {/snippet}
</Dialog>

<style>
  .picker { display: none; }
  .misses { display: grid; gap: 4px; max-height: min(320px, 45vh); overflow: auto; padding: 10px 12px; border-radius: var(--r); background: var(--surface-2); color: var(--text-2); overflow-wrap: anywhere; }
  .more-misses { margin-top: 8px; color: var(--text-3); font-size: 0.86rem; }
  .bar { display: flex; gap: 10px; flex-wrap: wrap; margin-bottom: 22px; }
  section + section { margin-top: 36px; }
  h2 { font-size: 1.16rem; margin-bottom: 14px; }
  .music-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(132px, 15vw, 186px), 1fr)); gap: clamp(16px, 1.8vw, 26px) clamp(12px, 1.4vw, 20px); }
  .wide { width: 100%; }
</style>
