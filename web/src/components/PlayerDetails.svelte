<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { Tabs as BitsTabs } from "bits-ui";
  import Check from "phosphor-svelte/lib/Check";
  import Star from "phosphor-svelte/lib/Star";
  import { CachePolicy, graphql, WorkCrumbStore, WorkDetailStore } from "$houdini";
  import { runtime, timecode } from "$format";
  import { fetchQuery, request } from "$lib/graphql.js";
  import { fetchChildren, player, subtitleFor } from "$lib/playback.svelte.js";
  import { usingLinkedServer } from "$lib/tokens.js";
  import Artwork from "$components/Artwork.svelte";
  import Face, { searchFor } from "$components/detail/Face.svelte";
  import Tabs from "$components/ui/Tabs.svelte";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import WorkCard from "$components/WorkCard.svelte";

  /**
   * What a phone held upright shows under the picture: the title, then tabs of
   * an episode's seasons, the file's chapters (`stops`, `playingStop` the one
   * playing, `thumbAt(seconds)` its trickplay tile), who's in it, and titles
   * like it. `onplay(episode)` plays an episode, `onseek(stop)` jumps to a stop,
   * and `onopen(href)` follows a link from here in the player's stead.
   */
  let { work = null, title, subtitle = null, onplay, stops = [], scenes = false, playingStop = 0, thumbAt = null, onseek, onopen } = $props();

  let isEpisode = $derived(work?.kind === "EPISODE");
  let expanded = $state(false);
  $effect(() => { work?.id; expanded = false; });

  const crumb = (id) => request(new WorkCrumbStore(), { id }, { policy: CachePolicy.CacheOrNetwork }).then((data) => data.work);
  const detail = (id) => request(new WorkDetailStore(), { id }, { policy: CachePolicy.CacheOrNetwork }).then((data) => data.work);

  // The show around an episode: its name, its seasons, and the one open.
  let series = $state(null);
  let seasons = $state([]);
  let season = $state(null);
  let episodes = $state(null);
  let parentId = $derived(isEpisode ? work.parentId : null);
  let libraryId = $derived(work?.libraryId);
  $effect(() => {
    series = null;
    seasons = [];
    season = null;
    episodes = null;
    if (!parentId) return;
    let stale = false;
    (async () => {
      const parent = await crumb(parentId);
      const show = parent?.kind === "SEASON" && parent.parentId ? await crumb(parent.parentId) : parent?.kind === "SERIES" ? parent : null;
      if (stale) return;
      series = show;
      season = parent?.kind === "SEASON" ? parent.id : null;
      if (!season) episodes = await fetchChildren(libraryId, parentId);
      else if (show) {
        const all = (await fetchChildren(libraryId, show.id)).filter((item) => item.kind === "SEASON");
        if (!stale) seasons = all;
      }
    })().catch(() => { if (!stale) episodes = []; });
    return () => { stale = true; };
  });
  // A season's episodes, read again whenever it's chosen.
  $effect(() => {
    if (!season || !libraryId) return;
    const id = season;
    let stale = false;
    episodes = null;
    fetchChildren(libraryId, id).then((items) => { if (!stale) episodes = items; }, () => { if (!stale) episodes = []; });
    return () => { stale = true; };
  });

  // ---- who's in it: an episode's own credits, then its series' -------------
  // A watch room's title comes without credits, so they're read here.
  let ownCredits = $state([]);
  $effect(() => {
    const id = work?.id;
    const given = work?.credits;
    ownCredits = given ?? [];
    if (!id || given) return;
    let stale = false;
    detail(id).then((found) => { if (!stale) ownCredits = found?.credits ?? []; }, () => {});
    return () => { stale = true; };
  });
  let seriesCredits = $state([]);
  let seriesId = $derived(series?.id);
  $effect(() => {
    seriesCredits = [];
    const id = seriesId;
    if (!id) return;
    let stale = false;
    detail(id).then((found) => { if (!stale) seriesCredits = found?.credits ?? []; }, () => {});
    return () => { stale = true; };
  });
  const CREW = ["Director", "Writer", "Producer", "Composer"];
  // Actors (and anyone else not crew) in billing order, then the crew by role.
  let people = $derived.by(() => {
    const seen = new Set();
    const all = [...ownCredits, ...seriesCredits].filter((credit) => {
      const key = `${credit.personId}\n${credit.role}\n${credit.character ?? ""}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
    return [...all.filter((credit) => !CREW.includes(credit.role)), ...CREW.flatMap((role) => all.filter((credit) => credit.role === role))];
  });

  // ---- titles like it ------------------------------------------------------
  const moreLike = graphql(`
    query MoreLikeThis($id: ID!) {
      moreLikeThis(id: $id, first: 12) { nodes { ...WorkCard } }
    }
  `);
  // A linked server's title would open on this one, where its id means nothing.
  let likeable = $derived(!!work?.id && !usingLinkedServer());
  let likeId = $derived(likeable ? work.id : null);
  let alike = $derived($moreLike.variables?.id === likeId ? $moreLike.data?.moreLikeThis.nodes ?? null : null);
  let alikeFailed = $derived($moreLike.variables?.id === likeId && !!$moreLike.errors?.length);

  // ---- tabs ------------------------------------------------------------------
  let tabs = $derived([
    isEpisode && { value: "episodes", label: "Episodes" },
    stops.length && { value: "chapters", label: scenes ? "Scenes" : "Chapters" },
    people.length && { value: "cast", label: "Cast" },
    likeable && { value: "more", label: "More like this" },
  ].filter(Boolean));
  // The viewer's choice carries on to the next episode while it has that tab.
  let chosen = $state(null);
  let tab = $derived(tabs.some((item) => item.value === chosen) ? chosen : tabs[0]?.value);
  // Read only once someone looks, then from the cache.
  $effect(() => { if (tab === "more" && likeId) fetchQuery(moreLike, { id: likeId }); });

  let tabbed = $state();
  // With the bar held at the top, the new tab starts from its own top.
  function choose() {
    const bar = tabbed?.querySelector("[role=tablist]");
    if (!bar) return;
    const lift = bar.getBoundingClientRect().top - tabbed.getBoundingClientRect().top;
    if (lift <= 1) return;
    let scroller = tabbed.parentElement;
    while (scroller && !/auto|scroll/.test(getComputedStyle(scroller).overflowY)) scroller = scroller.parentElement;
    if (scroller) scroller.scrollTop -= lift;
  }

  // A card's own handler runs first, and cancels the click a long press ends with.
  function follow(event) {
    const link = event.target.closest?.("a[href]");
    if (!link || event.defaultPrevented || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    onopen(link.getAttribute("href"));
  }

  const seasonName = (item) => (item.indexNumber === 0 ? "Specials" : item.indexNumber != null ? `Season ${item.indexNumber}` : item.title);
  let line = $derived(work ? [isEpisode ? subtitleFor(work) : "", work.year, runtime(work.runtimeMs)].filter(Boolean).join(" · ") : subtitle ?? "");
  let genres = $derived((work?.tags ?? []).filter((tag) => tag.namespace === "genre").map((tag) => tag.display));
  const progress = (item) => {
    const data = item.userData;
    return !data || data.played || !data.positionMs || !item.runtimeMs ? 0 : Math.min(1, data.positionMs / item.runtimeMs);
  };
  // A row's thumb is 128px wide and 16:9; a tile of another shape fills it.
  const THUMB_W = 128;
  const THUMB_H = 72;
</script>

<div class="about">
  {#if isEpisode && series}<p class="eyebrow">{series.title}</p>{/if}
  <h2>{title}</h2>
  {#if line || work?.communityRating}
    <p class="line">{#if work?.communityRating && !isEpisode}<span class="rating"><Star size={13} weight="fill" />{work.communityRating.toFixed(1)}</span>{/if}{line}</p>
  {/if}
  {#if genres.length}<p class="genres">{genres.join(" · ")}</p>{/if}
  {#if work?.tagline && !isEpisode}<p class="tagline">{work.tagline}</p>{/if}
  {#if work?.overview}
    <button class="overview" class:expanded onclick={() => (expanded = !expanded)} aria-expanded={expanded}><span class:clamp-2={!expanded}>{work.overview}</span></button>
  {/if}
</div>

{#if tabs.length}
  <!-- Only links' clicks, which keys make too. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="tabbed" bind:this={tabbed} onclick={follow}>
    <Tabs line items={tabs} label="About this title" bind:value={() => tab, (next) => (chosen = next)} onchange={choose}>
      {#if isEpisode}
        <BitsTabs.Content value="episodes" class="tab-body">
          {#if seasons.length > 1}
            <div class="seasons" role="radiogroup" aria-label="Season">
              {#each seasons as item (item.id)}<button role="radio" aria-checked={item.id === season} class:on={item.id === season} onclick={() => (season = item.id)}>{seasonName(item)}</button>{/each}
            </div>
          {/if}
          {#if episodes == null}
            <ol class="rows" aria-hidden="true">{#each [0, 1, 2] as _}<li class="row"><span class="thumb skeleton"></span><span class="skeleton text"></span></li>{/each}</ol>
          {:else if !episodes.length}
            <p class="empty-note note">Nothing else in this season yet.</p>
          {:else}
            <ol class="rows stagger">
              {#each episodes as item, index (item.id)}
                {@const here = item.id === work.id}
                <li style:--i={index}>
                  <button class="row" class:here class:watched={item.userData?.played} aria-current={here ? "true" : undefined} disabled={here || player.preparing === item.id} onclick={() => onplay(item)}>
                    <span class="thumb">
                      <Artwork work={item} kind="thumb" width={140} fallback={series} />
                      {#if player.preparing === item.id}<span class="busy"><span class="spinner sm"></span></span>{/if}
                      {#if progress(item)}<span class="bar"><span style:width="{progress(item) * 100}%"></span></span>{/if}
                    </span>
                    <span class="text">
                      <strong class="clamp-2"><span class="num tabular">{item.indexNumber ?? index + 1}</span>{item.title}</strong>
                      <small>
                        {#if here}<span class="now">Playing</span>{/if}
                        {#if runtime(item.runtimeMs)}<span>{runtime(item.runtimeMs)}</span>{/if}
                        {#if item.userData?.played}<span class="seen"><Check size={12} weight="bold" />Watched</span>{/if}
                      </small>
                    </span>
                  </button>
                </li>
              {/each}
            </ol>
          {/if}
        </BitsTabs.Content>
      {/if}

      {#if stops.length}
        <BitsTabs.Content value="chapters" class="tab-body">
          <ol class="rows stagger">
            {#each stops as stop, index (stop.positionMs)}
              {@const here = index === playingStop}
              {@const tile = thumbAt?.(stop.positionMs / 1000)}
              <li style:--i={index}>
                <button class="row" class:here aria-current={here ? "true" : undefined} onclick={() => onseek(stop)}>
                  <span class="thumb frame">
                    {#if tile}<span class="tile" style:width="{tile.w}px" style:height="{tile.h}px" style:background-image="url({tile.url})" style:background-position="-{tile.x}px -{tile.y}px" style:--k={Math.max(THUMB_W / tile.w, THUMB_H / tile.h)}></span>{/if}
                  </span>
                  <span class="text">
                    <strong class="clamp-2">{stop.title || `${scenes ? "Scene" : "Chapter"} ${index + 1}`}</strong>
                    <small>{#if here}<span class="now">Now</span>{/if}<span class="tabular">{timecode(stop.positionMs)}</span></small>
                  </span>
                </button>
              </li>
            {/each}
          </ol>
        </BitsTabs.Content>
      {/if}

      {#if people.length}
        <BitsTabs.Content value="cast" class="tab-body">
          <ul class="people">
            {#each people as person (`${person.personId}\n${person.role}\n${person.character ?? ""}`)}
              {@const crew = CREW.includes(person.role)}
              <li>
                <a class="person" href={searchFor(person.name)}>
                  <Face {person} size={48} />
                  <span class="text">
                    <strong>{person.name}</strong>
                    {#if crew || person.character || person.role}<small>{crew ? person.role : person.character ?? person.role}</small>{/if}
                  </span>
                </a>
              </li>
            {/each}
          </ul>
        </BitsTabs.Content>
      {/if}

      {#if likeable}
        <BitsTabs.Content value="more" class="tab-body">
          {#if alike?.length}
            <div class="alike stagger">{#each alike as item, index (item.id)}<div style:--i={index}><WorkCard work={item} key="alike:{item.id}" width={120} /></div>{/each}</div>
          {:else if alike || alikeFailed}
            <p class="empty-note note">{alikeFailed ? "Couldn’t find titles like this one." : "Nothing like it in your libraries yet."}</p>
          {:else}
            <div class="alike" aria-busy="true"><PosterSkeleton count={6} /></div>
          {/if}
        </BitsTabs.Content>
      {/if}
    </Tabs>
  </div>
{/if}

<style>
  .about { display: grid; gap: 6px; padding: 16px 16px 14px; }
  .eyebrow { margin-bottom: -2px; }
  h2 { font-size: 1.24rem; font-weight: 700; letter-spacing: -0.02em; }
  .line { display: flex; align-items: center; gap: 10px; color: var(--text-2); font-size: 0.88rem; font-weight: 550; }
  .rating { display: inline-flex; align-items: center; gap: 4px; color: var(--warning); }
  .genres { color: var(--text-3); font-size: 0.84rem; }
  .tagline { color: var(--text-2); font-style: italic; font-size: 0.92rem; }
  .overview { margin-top: 4px; text-align: left; color: var(--text-2); font-size: 0.92rem; line-height: 1.55; border-radius: 8px; }

  /* The bar holds under the picture; a panel at least fills the rest of the screen,
     so changing tabs there doesn't drop it back down the page. */
  .tabbed :global(.tabs.line) { position: sticky; top: var(--stage-h, 0px); z-index: 2; }
  .tabbed :global(.tab-body) { min-height: calc(100dvh - var(--stage-h, 0px) - 44px); padding: 8px 0 24px; }
  .note { padding: 8px 16px; }

  .seasons { display: flex; gap: 6px; overflow-x: auto; scrollbar-width: none; padding: 6px 16px 10px; }
  .seasons button { flex: none; height: 32px; padding: 0 13px; border-radius: 999px; border: 1px solid var(--line-strong); color: var(--text-2); font-size: 0.84rem; font-weight: 600; transition: background var(--t), color var(--t), border-color var(--t); }
  .seasons button.on { background: var(--text); border-color: var(--text); color: var(--bg); }
  .rows { display: grid; }
  .row { display: grid; grid-template-columns: 128px minmax(0, 1fr); gap: 12px; align-items: center; width: 100%; padding: 7px 16px; text-align: left; transition: background var(--t-fast); }
  .row:active:not(:disabled) { background: var(--surface-2); }
  .row:disabled { cursor: default; }
  .row.here { background: var(--accent-soft); }
  .thumb { position: relative; display: block; border-radius: var(--r-s); overflow: hidden; aspect-ratio: 16 / 9; }
  .thumb.skeleton { border-radius: var(--r-s); }
  .frame { background: var(--surface-2); }
  .tile { position: absolute; left: 50%; top: 50%; background-repeat: no-repeat; transform: translate(-50%, -50%) scale(var(--k)); }
  .row.watched:not(.here) .thumb :global(img) { filter: saturate(0.6) brightness(0.8); }
  .busy { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(0 0 0 / 0.45); }
  .bar { position: absolute; left: 6px; right: 6px; bottom: 5px; height: 3px; border-radius: 9px; background: rgb(255 255 255 / 0.25); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--accent); }
  .text { display: grid; gap: 3px; min-width: 0; }
  .text strong { font-size: 0.92rem; font-weight: 600; line-height: 1.3; }
  .num { margin-right: 7px; color: var(--text-3); font-weight: 600; }
  .text small { display: flex; flex-wrap: wrap; gap: 4px 10px; color: var(--text-3); font-size: 0.8rem; }
  .now { color: var(--accent); font-weight: 650; }
  .seen { display: inline-flex; align-items: center; gap: 3px; color: var(--accent); font-weight: 600; }
  .skeleton.text { height: 32px; }

  .people { display: grid; list-style: none; margin: 0; padding: 0; }
  .person { display: grid; grid-template-columns: 48px minmax(0, 1fr); gap: 14px; align-items: center; padding: 7px 16px; transition: background var(--t-fast); }
  .person:active { background: var(--surface-2); }
  .person strong, .person small { display: block; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .alike { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 16px 10px; padding: 8px 16px 0; }
</style>
