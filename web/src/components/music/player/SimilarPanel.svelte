<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Similar tracks (DESIGN.md Music): what in the library sounds like the
     playing track. A row plays them all from there; the track menu queues one. -->
<script>
  import Waveform from "phosphor-svelte/lib/Waveform";
  import { CachePolicy, MusicSimilarTracksStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import State from "$components/State.svelte";
  import TrackList from "$components/music/browse/TrackList.svelte";
  import TrackSkeleton from "$components/music/browse/TrackSkeleton.svelte";

  let { onclose } = $props();

  let tracks = $state(null);
  let failed = $state("");
  let trackId = $derived(music.current?.track?.id);
  $effect(() => {
    const id = trackId;
    tracks = null;
    failed = "";
    if (!id) return;
    let stale = false;
    request(new MusicSimilarTracksStore(), { id }, { policy: CachePolicy.CacheOrNetwork }).then(
      (data) => { if (!stale) tracks = data.work?.similar ?? []; },
      (cause) => { if (!stale) failed = cause instanceof Error ? cause.message : String(cause); },
    );
    return () => { stale = true; };
  });
</script>

<div class="head">
  <h3>Similar tracks</h3>
  <button class="btn ghost sm" onclick={onclose}>Done</button>
</div>

<div class="body">
  {#if failed}
    <State kind="error" title="Similar tracks didn’t load" message={failed} compact />
  {:else if !tracks}
    <div aria-busy="true"><TrackSkeleton count={6} art /></div>
  {:else if !tracks.length}
    <State icon={Waveform} title="Nothing close yet" message="Tracks show here once the server has listened to enough of the library to compare them." compact />
  {:else}
    <TrackList {tracks} art label="Tracks like {music.current?.track?.title ?? 'this'}" onplay={(track) => playMusic({ works: tracks.map((each) => each.id) }, { startWorkId: track.id })} />
  {/if}
</div>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; padding: 12px 12px 8px 16px; border-bottom: 1px solid var(--line); }
  h3 { font-size: 1rem; }
  .body { overflow-y: auto; padding: 8px 4px 16px; scrollbar-width: thin; }
</style>
