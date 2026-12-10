<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ChartBar from "phosphor-svelte/lib/ChartBar";
  import Clock from "phosphor-svelte/lib/Clock";
  import Headphones from "phosphor-svelte/lib/Headphones";
  import Play from "phosphor-svelte/lib/Play";
  import Radio from "phosphor-svelte/lib/Radio";
  import { goto } from "$app/navigation";
  import { failure, refetch } from "$lib/graphql.js";
  import { music, playMusic, startRadio } from "$lib/music/player.svelte.js";
  import { LISTENING_PERIODS, listenedTime, listeningSeries, listensLabel } from "$music/stats";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import BarChart from "$components/admin/stats/BarChart.svelte";
  import MusicCard from "$components/music/browse/MusicCard.svelte";
  import MusicRail from "$components/music/browse/MusicRail.svelte";
  import SquareSkeleton from "$components/music/browse/SquareSkeleton.svelte";
  import TrackList from "$components/music/browse/TrackList.svelte";

  /**
   * Your listening (DESIGN.md Music): how long and how often the viewer
   * listened over a period they pick, day by day, and what they played most,
   * each a press from playing again. The period is in the URL, so it's linked.
   */
  let { data: route } = $props();
  let store = $derived(route.listening);
  let stats = $derived($store.data?.myListeningStats);
  let period = $derived(LISTENING_PERIODS.find((each) => each.value === route.period) ?? LISTENING_PERIODS[1]);
  let series = $derived(listeningSeries(stats?.days ?? []));
  let points = $derived(series.points.map((point) => ({ start: point.start, plays: point.listens, watchedMs: point.listenedMs })));
  const withId = (entries) => (entries ?? []).map((entry) => ({ ...entry, id: entry.work.id }));
  let artists = $derived(withId(stats?.topArtists));
  let albums = $derived(withId(stats?.topAlbums));
  let tracks = $derived((stats?.topTracks ?? []).map((entry) => entry.work));
  let genres = $derived((stats?.topGenres ?? []).filter((entry) => entry.tag));
  let busy = $derived(music.preparing === "listening:top");

  function pick(value) {
    goto(`?period=${value}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
  const playTop = (from) => playMusic({ works: tracks.map((track) => track.id) }, { key: "listening:top", startWorkId: from?.id });
</script>

<svelte:head><title>Your listening · Music · NoFlex</title></svelte:head>

<header class="head">
  <a class="back" href="/music"><ArrowLeft size={16} />Home</a>
  <div class="title">
    <h2>Your listening</h2>
    <Segmented value={period.value} items={LISTENING_PERIODS.map(({ value, label }) => ({ value, label }))} label="Period" onchange={pick} />
  </div>
</header>

{#if failure($store) && !stats}
  <State kind="error" title="Your listening didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if !stats}
  <div class="page-skeleton" aria-busy="true">
    <div class="skeleton tiles-skel"></div>
    <div class="skeleton chart-skel"></div>
    <div class="cards"><SquareSkeleton count={6} /></div>
  </div>
{:else if !stats.listens}
  <State icon={Headphones} title="Nothing heard {period.value === 'ALL_TIME' ? 'yet' : `in ${period.long}`}" message="Tracks you listen to the end of show here: how long you listened, and what you played most." />
{:else}
  <div class="body" class:dim={$store.fetching}>
    <div class="tiles stagger">
      <div class="tile" style:--i={0}><span class="tile-label"><Clock size={14} />Time listened</span><strong class="tabular">{listenedTime(stats.listenedMs)}</strong><small>over {period.long}</small></div>
      <div class="tile" style:--i={1}><span class="tile-label"><Headphones size={14} />Listens</span><strong class="tabular">{stats.listens.toLocaleString()}</strong><small>tracks heard to the end</small></div>
      {#if artists[0]}<div class="tile" style:--i={2}><span class="tile-label"><ChartBar size={14} />Top artist</span><strong class="clip">{artists[0].work.title}</strong><small>{listensLabel(artists[0].listens)}</small></div>{/if}
      {#if genres[0]}<div class="tile" style:--i={3}><span class="tile-label"><Radio size={14} />Top genre</span><strong class="clip">{genres[0].tag.display}</strong><small>{listensLabel(genres[0].listens)}</small></div>{/if}
    </div>

    <section class="panel chart" aria-labelledby="listening-chart">
      <h3 id="listening-chart">Time listened per {series.bucket.toLowerCase()}</h3>
      <BarChart {points} bucket={series.bucket} metric="hours" noun="listen" timeLabel="Listened" label="Time listened over {period.long}" />
    </section>

    {#if artists.length}
      <MusicRail title="Top artists" items={artists}>
        {#snippet card(entry, key)}<MusicCard work={entry.work} {key} meta={listensLabel(entry.listens)} />{/snippet}
      </MusicRail>
    {/if}
    {#if albums.length}
      <MusicRail title="Top albums" items={albums}>
        {#snippet card(entry, key)}<MusicCard work={entry.work} {key} meta={listensLabel(entry.listens)} />{/snippet}
      </MusicRail>
    {/if}
    {#if tracks.length}
      <section class="top-tracks" aria-labelledby="top-tracks">
        <header class="section-head">
          <h2 id="top-tracks">Top tracks</h2>
          <button class="btn sm" disabled={busy} onclick={() => playTop()}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={16} weight="fill" />{/if}Play them</button>
        </header>
        <TrackList {tracks} art artists label="Your top tracks" onplay={playTop} />
      </section>
    {/if}
    {#if genres.length}
      <section aria-labelledby="top-genres">
        <h2 id="top-genres">Top genres</h2>
        <div class="genres">
          {#each genres as entry (entry.tag.id)}
            <Chip label={entry.tag.display} detail={listensLabel(entry.listens)} icon={Radio} size="regular" look="outline" title="Start {entry.tag.display} radio"
              onclick={() => startRadio({ kind: "GENRE", value: entry.tag.slug })} />
          {/each}
        </div>
      </section>
    {/if}
  </div>
{/if}

<style>
  .head { display: grid; justify-items: start; gap: 4px; margin-bottom: 22px; }
  .back { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: 0.86rem; font-weight: 600; margin-bottom: 6px; }
  .back:hover { color: var(--text); }
  .title { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px 20px; width: 100%; }
  h2 { font-size: 1.16rem; }
  .title h2 { font-size: clamp(1.6rem, 3vw, 2.3rem); letter-spacing: -0.03em; line-height: 1.1; }
  .body { display: grid; gap: 34px; min-width: 0; transition: opacity var(--t); }
  .body.dim { opacity: 0.6; }
  .tiles { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 150px), 1fr)); gap: 12px; }
  .tile { display: grid; gap: 4px; padding: 14px 16px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  .tile-label { display: inline-flex; align-items: center; gap: 6px; color: var(--text-3); font-size: 0.8rem; font-weight: 600; }
  .tile strong { font-size: 1.5rem; font-weight: 700; letter-spacing: -0.02em; }
  .tile small { color: var(--text-3); font-size: 0.8rem; }
  .clip { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chart h3 { font-size: 1rem; font-weight: 650; margin-bottom: 16px; }
  .section-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 10px; }
  .genres { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
  .page-skeleton { display: grid; gap: 24px; }
  .tiles-skel { height: 92px; border-radius: var(--r); }
  .chart-skel { height: 280px; border-radius: var(--r-l); }
  .cards { display: grid; grid-auto-flow: column; grid-auto-columns: clamp(132px, 14vw, 184px); gap: 16px; overflow: hidden; }
</style>
