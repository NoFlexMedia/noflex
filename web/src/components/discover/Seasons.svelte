<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import Check from "phosphor-svelte/lib/Check";
  import Plus from "phosphor-svelte/lib/Plus";
  import { slide } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import { DiscoverSeasonStore } from "$houdini";
  import { runtime } from "$format";
  import { date } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { canRequest, idInputs, mergeIds, openRequest, requestFor } from "$lib/requests.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import Chip from "$components/ui/Chip.svelte";

  /**
   * A series' seasons as its discovery provider lists them, each saying how
   * much of it the library holds, with Request for what's missing. `missing`
   * lists only seasons the library lacks some of, for a library series' page,
   * which passes the library's `ids` for the series so its seasons and
   * requests carry every id it's known by.
   */
  let { title, ids = [], missing = false } = $props();

  let item = $derived({ ...title.item, externalIds: mergeIds(ids, title.item.externalIds) });
  let seasons = $derived(title.seasons.filter((season) => (season.number > 0 || season.episodeCount > 0) && (!missing || season.availability !== "FULL")));
  let req = $derived(requestFor(item));
  // A whole-series request covers every season; one naming seasons covers those.
  const requested = (number) => !!req && (!req.seasons.length || req.seasons.includes(number));
  let requestable = $derived(canRequest("SERIES"));

  let open = $state(null);
  let episodes = $state({});
  async function toggle(season) {
    open = open === season.number ? null : season.number;
    if (open == null || episodes[season.number]) return;
    episodes = { ...episodes, [season.number]: { loading: true, list: [], error: "" } };
    try {
      const data = await request(new DiscoverSeasonStore(), { series: idInputs(item.externalIds), number: season.number });
      episodes = { ...episodes, [season.number]: { loading: false, list: data.discoverSeason.episodes, error: "" } };
    } catch (cause) {
      episodes = { ...episodes, [season.number]: { loading: false, list: [], error: cause.message } };
    }
  }
  const aired = (episode) => !episode.airDate || Date.parse(episode.airDate) <= Date.now();
  const label = (season) => season.title || (season.number ? `Season ${season.number}` : "Specials");
  // Complete means every aired episode, so a season still airing can be whole.
  function holding(season) {
    const aired = season.airedEpisodeCount;
    const airing = aired != null && aired < season.episodeCount;
    if (season.availability === "FULL") return airing ? "All aired episodes in your library" : "In your library";
    if (season.availability === "PARTIAL") {
      const of = aired ?? season.episodeCount;
      return of ? `${season.episodesInLibrary} of ${of} ${airing ? "aired episodes" : "episodes"} in your library` : `${season.episodesInLibrary} ${season.episodesInLibrary === 1 ? "episode" : "episodes"} in your library`;
    }
    return `${season.episodeCount} ${season.episodeCount === 1 ? "episode" : "episodes"} · not in your library`;
  }
  /** How full the meter is: the share of aired episodes here, else of those listed. */
  function filled(season) {
    const of = season.airedEpisodeCount || season.episodeCount;
    return of ? Math.min(100, (season.episodesInLibrary / of) * 100) : 0;
  }
</script>

{#if seasons.length}
  <section class="section seasons">
    <div class="section-head">
      <h2>{missing ? "Missing from your library" : "Seasons"}</h2>
      {#if missing && requestable && !req}<button class="btn sm" onclick={() => openRequest(item, seasons.map((season) => season.number))}><Plus size={15} weight="bold" />Request what’s missing</button>{/if}
    </div>
    <ul class="list-rows stagger">
      {#each seasons as season, index (`${season.number}:${index}`)}
        {@const have = season.availability === "FULL"}
        <li style:--i={index}>
          <div class="row">
            <span class="thumb"><Artwork work={{ title: label(season), kind: "SEASON", images: season.posterUrl ? [{ kind: "PRIMARY", url: season.posterUrl }] : [] }} width={56} /></span>
            <button class="what" onclick={() => toggle(season)} aria-expanded={open === season.number}>
              <strong>{label(season)}{#if season.airDate}<small> · {new Date(season.airDate).getFullYear()}</small>{/if}</strong>
              <small class:have>{#if have}<Check size={13} weight="bold" />{/if}{holding(season)}</small>
              <span class="meter" aria-hidden="true"><span style:width="{filled(season)}%"></span></span>
            </button>
            {#if !have && requested(season.number)}
              <Chip label="Requested" tone="progress" />
            {:else if !have && requestable}
              <button class="btn sm" onclick={() => openRequest(item, [season.number])}><Plus size={14} weight="bold" />Request</button>
            {/if}
            <button class="icon-btn sm caret" class:open={open === season.number} aria-label="{open === season.number ? 'Hide' : 'Show'} episodes of {label(season)}" onclick={() => toggle(season)}><CaretDown size={16} /></button>
          </div>
          {#if open === season.number}
            {@const shown = episodes[season.number]}
            <div class="episodes" transition:slide={{ duration: motionMs(280), easing: expoOut }}>
              {#if shown?.loading}
                {#each Array(Math.min(4, season.episodeCount || 3)) as _}<div class="skeleton ep-skel"></div>{/each}
              {:else if shown?.error}
                <p class="faint">Episodes didn’t load. {shown.error}</p>
              {:else}
                <ol>
                  {#each shown?.list ?? [] as episode, epIndex (`${episode.episode}:${epIndex}`)}
                    <li class:have={episode.inLibrary}>
                      <span class="num tabular">{episode.episode}</span>
                      <span class="ep"><strong>{episode.title}</strong><small>{[episode.airDate ? date(episode.airDate) : "", runtime(episode.runtimeMs)].filter(Boolean).join(" · ")}</small></span>
                      <span class="state">{#if episode.inLibrary}<Check size={13} weight="bold" />In your library{:else if aired(episode)}Missing{:else}Not aired yet{/if}</span>
                    </li>
                  {/each}
                </ol>
              {/if}
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .seasons { margin-top: 56px; }
  .list-rows { display: grid; gap: 8px; max-width: 920px; }
  .list-rows > li { border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); overflow: hidden; }
  .row { display: flex; align-items: center; gap: 14px; padding: 10px 12px 10px 10px; }
  .thumb { width: 44px; flex: none; }
  .what { flex: 1; display: grid; gap: 3px; min-width: 0; text-align: left; }
  .what strong { font-size: 0.94rem; font-weight: 600; }
  .what strong small { color: var(--text-3); font-weight: 500; }
  .what > small { display: inline-flex; align-items: center; gap: 5px; color: var(--text-3); font-size: 0.82rem; }
  .what > small.have { color: var(--success); }
  .meter { height: 3px; max-width: 220px; border-radius: 9px; background: var(--surface-3); overflow: hidden; margin-top: 3px; }
  .meter span { display: block; height: 100%; background: var(--success); }
  .caret :global(svg) { transition: transform var(--t) var(--ease-out); }
  .caret.open :global(svg) { transform: rotate(180deg); }
  .episodes { padding: 0 14px 12px 68px; }
  .episodes ol { display: grid; }
  .episodes li { display: flex; align-items: baseline; gap: 12px; padding: 8px 0; border-top: 1px solid var(--line); font-size: 0.88rem; }
  .num { width: 24px; color: var(--text-3); text-align: right; flex: none; }
  .ep { flex: 1; display: grid; min-width: 0; }
  .ep strong { font-weight: 550; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ep small { color: var(--text-3); font-size: 0.78rem; }
  .state { display: inline-flex; align-items: center; gap: 5px; color: var(--text-3); font-size: 0.8rem; white-space: nowrap; }
  .have .state { color: var(--success); }
  .ep-skel { height: 34px; margin-top: 8px; border-radius: 8px; }
  @media (max-width: 560px) { .episodes { padding-left: 14px; } .thumb { display: none; } }
</style>
