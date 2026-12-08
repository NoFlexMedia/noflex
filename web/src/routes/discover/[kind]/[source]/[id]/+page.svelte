<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import BookmarkSimple from "phosphor-svelte/lib/BookmarkSimple";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Play from "phosphor-svelte/lib/Play";
  import Plus from "phosphor-svelte/lib/Plus";
  import Star from "phosphor-svelte/lib/Star";
  import { DiscoverStore } from "$houdini";
  import { tilt } from "$lib/actions/index.js";
  import { runtime } from "$format";
  import { date } from "$lib/format.js";
  import { failure, request, refetch } from "$lib/graphql.js";
  import { ambientColor } from "$lib/images.js";
  import { canRequest, cancelRequest, credits, discovery, ensureCredits, ensureWatchlist, idInputs, onWatchlist, openRequest, personHref, requestFor, statusLabel, toggleWatchlist } from "$lib/requests.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { ambient } from "$lib/ui.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import State from "$components/State.svelte";
  import Attributions from "$components/detail/Attributions.svelte";
  import Face from "$components/detail/Face.svelte";
  import DiscoverRail from "$components/discover/DiscoverRail.svelte";
  import Franchise from "$components/discover/Franchise.svelte";
  import Seasons from "$components/discover/Seasons.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import StatusChip from "$components/ui/StatusChip.svelte";
  import Tip from "$components/ui/Tip.svelte";

  let { data: route } = $props();
  let store = $derived(route.title);
  let title = $derived($store.data?.discoverTitle);
  let item = $derived(title?.item);
  let series = $derived(route.kind === "SERIES");
  $effect(() => { ensureWatchlist(); ensureCredits(); });

  let poster = $derived(item ? { title: item.title, kind: item.kind, images: item.posterUrl ? [{ kind: "PRIMARY", url: item.posterUrl }] : [] } : null);
  let backdrop = $derived(item?.backdropUrl ? { title: item.title, kind: item.kind, images: [{ kind: "BACKDROP", url: `${item.backdropUrl}?size=full` }] } : poster);
  let req = $derived(item ? requestFor(item) : null);
  let saved = $derived(item ? onWatchlist(item) : false);
  let requestable = $derived(!!item && canRequest(item.kind) && title.availability !== "FULL");
  let expanded = $state(false);

  $effect(() => {
    const url = item?.backdropUrl ?? item?.posterUrl;
    if (!url) { ambient.color = null; return; }
    let stale = false;
    ambientColor(mediaUrl(url)).then((color) => { if (!stale) ambient.color = color; });
    return () => { stale = true; ambient.color = null; };
  });

  // Like this, from the provider: read once the page is up, not before it paints.
  let similar = $state.raw([]);
  $effect(() => {
    similar = [];
    if (!item) return;
    const kind = route.kind;
    const asked = route.ids;
    // Every id the title carries, so any provider that knows one of them answers.
    const ids = item.externalIds.length ? idInputs(item.externalIds) : asked;
    request(new DiscoverStore(), { kind, list: "RECOMMENDED", input: { ids, query: null }, page: 1 })
      .then((data) => { if (route.ids === asked) similar = data.discover.items; }, () => {});
  });

  // A creator who also directs is credited twice; name them once.
  let directors = $derived([...new Map((title?.crew ?? []).filter((person) => /^(Director|Creator)$/.test(person.role ?? "")).map((person) => [person.name, person])).values()]);
  // Where the request came from, as My requests says it.
  const asked = (req) => (!req.mine ? "Someone asked for this" : req.onBehalf ? "Requested for you by an administrator" : req.origin === "WATCHLIST" ? "From your Watchlist" : "You asked for this");
  const holding = { FULL: "In your library", PARTIAL: "Partly in your library", NONE: "Not in your library" };
</script>

<svelte:head><title>{item?.title ?? "Loading"} · NoFlex</title></svelte:head>

{#if $store.fetching && !title}
  <div class="page detail">
    <div class="layout" aria-hidden="true">
      <div class="poster-col"><div class="poster skeleton"></div></div>
      <div class="info">
        <div class="skeleton bar eyebrow-skel"></div>
        <div class="skeleton bar title-skel"></div>
        <div class="skeleton bar meta-skel"></div>
        <div class="skeleton bar overview-skel"></div>
        <div class="actions"><div class="skeleton play-skel"></div><div class="skeleton lg-icon"></div></div>
      </div>
    </div>
  </div>
{:else if failure($store) && !title}
  <div class="page">
    {#if discovery.loaded && !discovery.enabled}
      <State icon={MagnifyingGlass} title="Discover is off" message="Titles outside the library show only while an administrator has Discover turned on."><a class="btn sm" href="/">Go home</a></State>
    {:else}
      <State kind="error" title="Couldn’t open this title" message={failure($store)} action={() => refetch(store)} />
    {/if}
  </div>
{:else if title}
  <div class="backdrop" aria-hidden="true">
    {#key item.backdropUrl}<Artwork work={backdrop} kind="backdrop" width={1600} eager rounded={false} />{/key}
  </div>

  <div class="page detail">
    <div class="layout">
      <div class="poster-col">
        <div class="poster" use:tilt={5} data-morph="title"><Artwork work={poster} kind="poster" width={300} eager /></div>
      </div>

      <section class="info">
        <p class="eyebrow">{series ? "Series" : "Film"} · <span class="held {title.availability.toLowerCase()}">{holding[title.availability]}</span></p>
        <h1>{item.title}</h1>
        {#if item.originalTitle && item.originalTitle !== item.title}<p class="original">{item.originalTitle}</p>{/if}

        <div class="meta">
          {#if item.rating}<span class="rating"><Star size={14} weight="fill" />{item.rating.toFixed(1)}</span>{/if}
          {#each [item.year, runtime(title.runtimeMs), series && title.seasons.length ? `${title.seasons.filter((s) => s.number > 0).length} seasons` : "", title.status].filter(Boolean) as part}<span class="part">{part}</span>{/each}
          {#if title.certification}<Chip label={title.certification} shape="square" look="outline" />{/if}
        </div>
        {#if item.genres.length}<p class="genres">{item.genres.join(" · ")}</p>{/if}
        {#if title.tagline}<p class="tagline">{title.tagline}</p>{/if}
        {#if item.overview}
          <button class="overview" class:expanded onclick={() => (expanded = !expanded)} aria-expanded={expanded}><span class:clamp-3={!expanded}>{item.overview}</span></button>
        {/if}
        {#if directors.length}<p class="by">{series ? "Created by" : "Directed by"} {#each directors as person, index (`${person.name}\0${index}`)}{index ? ", " : ""}{#if personHref(person)}<a href={personHref(person)}>{person.name}</a>{:else}{person.name}{/if}{/each}</p>{/if}

        <div class="actions">
          {#if item.work}
            <a class="btn light lg play" href="/works/{item.work.id}"><Play size={19} weight="fill" />Watch in your library</a>
          {/if}
          {#if req}
            <div class="requested">
              <StatusChip request={req} size="regular" />
              <small>{asked(req)}{#if req.status === "AVAILABLE" || req.status === "PARTIALLY_AVAILABLE"}. It plays in your library now.{:else}. We’ll let you know when it’s ready.{/if}</small>
              {#if req.canCancel}<button class="btn ghost sm" onclick={() => cancelRequest(req)}>Withdraw</button>{/if}
            </div>
            {#if series && requestable}<button class="btn glass" onclick={() => openRequest(item)}><Plus size={16} weight="bold" />Request more</button>{/if}
          {:else if requestable}
            <button class="btn primary lg play" onclick={() => openRequest(item)}><Plus size={19} weight="bold" />Request</button>
          {:else if !item.work && !canRequest(item.kind)}
            <span class="faint note">{discovery.acquisition ? `You can’t request ${series ? "series" : "films"} here.` : "Requests aren’t set up on this server."}</span>
          {/if}
          <Tip text={saved ? "Remove from watchlist" : "Add to watchlist"}>
            {#snippet children(props)}
              <button {...props} class="icon-btn glass lg-icon" class:on={saved} aria-pressed={saved} aria-label="Watchlist" onclick={() => toggleWatchlist(item)}><BookmarkSimple size={20} weight={saved ? "fill" : "regular"} /></button>
            {/snippet}
          </Tip>
          {#if title.trailerUrl}<a class="btn ghost" href={title.trailerUrl} target="_blank" rel="noopener noreferrer"><ArrowSquareOut size={16} />Trailer</a>{/if}
        </div>
        {#if req}<p class="sr-only" aria-live="polite">{statusLabel(req)}</p>{/if}
        {#if title.nextAirDate}<p class="faint next">Next episode {date(title.nextAirDate, { dateStyle: "long" })}</p>{/if}
        {#if title.studios.length}<p class="faint studios">{title.studios.join(" · ")}</p>{/if}
      </section>
    </div>

    {#if series}<Seasons {title} />{/if}

    {#if title.cast.length}
      <section class="section credits">
        <div class="section-head"><h2>Cast</h2></div>
        <ul class="cast">
          {#each title.cast.slice(0, 30) as person, index (index)}
            {@const href = personHref(person)}
            <li>
              <svelte:element this={href ? "a" : "span"} {href} class="person">
                <Face person={{ name: person.name, photo: person.photoUrl ? { kind: "PRIMARY", url: person.photoUrl } : null }} size={84} />
                <strong>{person.name}</strong>
                {#if person.role}<small>{person.role}</small>{/if}
              </svelte:element>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if title.collection}<Franchise collection={title.collection} />{/if}
    {#if similar.length}<DiscoverRail title="More like this" items={similar} id="similar" />{/if}

    <Attributions attributions={credits.byProvider[item.provider] ? [credits.byProvider[item.provider]] : []} />
  </div>
{/if}

<style>
  .backdrop { position: absolute; inset: 0 0 auto 0; height: min(78vh, 820px); z-index: -1; overflow: hidden; mask-image: linear-gradient(to bottom, #000 30%, transparent 100%); }
  .backdrop :global(.art) { position: absolute; inset: 0; aspect-ratio: auto; height: 100%; }
  .backdrop :global(img) { opacity: 0.55 !important; }
  .backdrop::after { content: ""; position: absolute; inset: 0; background: linear-gradient(90deg, rgb(7 8 11 / 0.92), rgb(7 8 11 / 0.5) 45%, rgb(7 8 11 / 0.2)), radial-gradient(80% 60% at 70% 20%, transparent, rgb(7 8 11 / 0.4)); }
  .detail { padding-top: calc(var(--topbar-h) + clamp(28px, 10vh, 120px)); }
  .layout { display: grid; grid-template-columns: clamp(180px, 20vw, 290px) minmax(0, 1fr); gap: clamp(24px, 4vw, 56px); align-items: start; }
  .poster { border-radius: var(--r-l); box-shadow: 0 40px 80px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.06); transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)); transition: transform 600ms var(--ease-out); }
  .poster:global([data-tilting]) { transition: transform 120ms linear; }
  .poster.skeleton { aspect-ratio: 2 / 3; }
  .poster :global(.art) { border-radius: var(--r-l); }
  .skeleton.bar { border-radius: 8px; }
  .eyebrow-skel { width: 90px; height: 13px; }
  .title-skel { width: min(520px, 80%); height: clamp(2.2rem, 4.8vw, 4rem); }
  .meta-skel { width: 220px; height: 16px; }
  .overview-skel { width: min(640px, 90%); height: 78px; }
  .play-skel { width: 168px; height: 50px; border-radius: 999px; }
  .skeleton.lg-icon { border-radius: 50%; }
  .info { display: grid; gap: 14px; max-width: 860px; }
  .held.full { color: var(--success); }
  .held.partial { color: var(--warning); }
  h1 { font-size: clamp(2.2rem, 4.8vw, 4rem); font-weight: 750; letter-spacing: -0.045em; line-height: 1; animation: fade-up 600ms var(--ease-out) both; }
  .original { color: var(--text-3); font-size: 0.96rem; margin-top: -6px; }
  .meta { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; color: var(--text-2); font-weight: 550; font-size: 0.94rem; }
  .meta .part + .part::before { content: "·"; margin-right: 14px; color: var(--text-3); }
  .rating { display: inline-flex; align-items: center; gap: 5px; color: var(--warning); }
  .genres { color: var(--text-3); font-size: 0.92rem; margin-top: -6px; }
  .tagline { font-size: 1.08rem; font-style: italic; color: var(--text-2); }
  .overview { text-align: left; color: var(--text-2); font-size: 1.02rem; line-height: 1.6; max-width: 720px; cursor: pointer; border-radius: 8px; }
  .overview:hover { color: var(--text); }
  .by { color: var(--text-2); font-size: 0.92rem; }
  .by a { color: var(--text); font-weight: 600; }
  .by a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 8px; }
  .play { min-width: 168px; }
  .lg-icon { width: 50px; height: 50px; }
  .lg-icon.on { color: var(--accent); }
  .requested { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; min-height: 50px; padding: 6px 8px 6px 12px; border-radius: 999px; background: var(--surface-2); border: 1px solid var(--line); }
  .requested small { color: var(--text-2); font-size: 0.86rem; }
  .note { font-size: 0.9rem; }
  .next, .studios { font-size: 0.88rem; }
  .credits { margin-top: 56px; }
  .cast { display: grid; grid-auto-flow: column; grid-auto-columns: 112px; gap: 14px; overflow-x: auto; padding: 4px 2px 10px; scroll-snap-type: x proximity; scrollbar-width: none; }
  .cast li { scroll-snap-align: start; min-width: 0; }
  .person { display: grid; justify-items: center; gap: 2px; text-align: center; }
  .person :global(.face) { margin-bottom: 8px; transition: transform var(--t) var(--ease-out), box-shadow var(--t); }
  a.person:hover :global(.face) { transform: translateY(-2px); box-shadow: 0 0 0 1px rgb(255 255 255 / 0.2); }
  .person strong { font-size: 0.84rem; font-weight: 600; line-height: 1.25; max-width: 100%; }
  .person small { color: var(--text-3); font-size: 0.78rem; line-height: 1.25; max-width: 100%; }
  @media (max-width: 759px) {
    .layout { grid-template-columns: 1fr; }
    .poster-col { width: 44%; max-width: 200px; }
    .detail { padding-top: calc(var(--topbar-h) + 16px); }
    .play { flex: 1; }
    .requested { border-radius: var(--r-l); }
  }
</style>
