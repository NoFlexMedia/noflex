<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import { MusicAlbumsByIdStore } from "$houdini";
  import { failure, fetchQuery, refetch } from "$lib/graphql.js";
  import { recentAlbumIds } from "$lib/musicBrowse.js";
  import State from "$components/State.svelte";
  import MixCard from "$components/music/browse/MixCard.svelte";
  import MusicRail from "$components/music/browse/MusicRail.svelte";
  import RadioLaunchers from "$components/music/browse/RadioLaunchers.svelte";
  import ResumeCard from "$components/music/browse/ResumeCard.svelte";
  import SonicSage from "$components/music/browse/SonicSage.svelte";
  import SquareSkeleton from "$components/music/browse/SquareSkeleton.svelte";

  let { data: route } = $props();
  let home = $derived(route.home);
  let queues = $derived(route.queues);
  let data = $derived($home.data);

  let mixes = $derived(data?.musicMixes ?? []);
  let added = $derived(data?.recentlyAddedAlbums.nodes ?? []);
  let resume = $derived(($queues.data?.myPlayQueues ?? []).filter((queue) => queue.length > 0));

  // Played tracks stand for their albums, which are read once the list is in.
  const played = new MusicAlbumsByIdStore();
  let playedIds = $derived(recentAlbumIds(data?.recentlyPlayed.nodes ?? []));
  $effect(() => { if (playedIds.length) fetchQuery(played, { ids: playedIds }); });
  let recent = $derived(playedIds.length ? $played.data?.worksById ?? [] : []);
</script>

<svelte:head><title>Music · NoFlex</title></svelte:head>

{#snippet skeleton()}
  <div class="rail-skeleton" aria-hidden="true"><div class="skeleton heading"></div><div class="cards"><SquareSkeleton count={7} /></div></div>
{/snippet}

<div class="home">
  <SonicSage />

  {#if failure($home) && !data}
    <State kind="error" title="Music didn’t load" message={failure($home)} action={() => refetch(home)} />
  {:else if !data}
    <div class="rails" aria-busy="true">{@render skeleton()}{@render skeleton()}</div>
  {:else if !added.length && !mixes.some((mix) => mix.artwork.length)}
    <State icon={MusicNotes} title="No music yet" message="Albums show here once a music library has been scanned." />
  {:else}
    <div class="rails">
      {#if resume.length}
        <MusicRail title="Pick up where you left off" items={resume}>
          {#snippet card(queue)}<ResumeCard {queue} />{/snippet}
        </MusicRail>
      {/if}
      {#if mixes.length}
        <MusicRail title="Mixes for you" eyebrow="Made from your listening" items={mixes}>
          {#snippet card(mix)}<MixCard {mix} />{/snippet}
        </MusicRail>
      {/if}
      <RadioLaunchers />
      {#if recent.length}<MusicRail title="Recently played" items={recent} />{/if}
      {#if added.length}<MusicRail title="Recently added" items={added} href="/music/albums" />{/if}
    </div>
  {/if}
</div>

<style>
  .home { display: grid; gap: 34px; min-width: 0; }
  .rails { display: grid; gap: 38px; min-width: 0; }
  .heading { width: 200px; height: 22px; border-radius: 8px; margin-bottom: 16px; }
  .cards { display: grid; grid-auto-flow: column; grid-auto-columns: clamp(132px, 14vw, 184px); gap: 16px; overflow: hidden; }
</style>
