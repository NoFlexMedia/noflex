<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import X from "phosphor-svelte/lib/X";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import { goto, pushState } from "$app/navigation";
  import { page } from "$app/state";
  import { untrack } from "svelte";
  import { ToggleGroup } from "bits-ui";
  import { SearchStore } from "$houdini";
  import { inview } from "$lib/actions/index.js";
  import { mergeSearchHits } from "$lib/merge.js";
  import { connectedServers, serverRequest, tagged } from "$lib/servers.svelte.js";
  import { titleCase } from "$format";
  import { failure, fetchQuery, nextPage } from "$lib/graphql.js";
  import { kindLabel, PhotoFinder, searchesPhotos } from "$lib/photos/find.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt } from "$lib/ui.svelte.js";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";

  const MODES = [["HYBRID", "Balanced"], ["LEXICAL", "Exact words"], ["VECTOR", "Meaning"]];
  const KINDS = ["MOVIE", "SERIES", "EPISODE", "ALBUM", "TRACK", "ARTIST", "AUDIO_BOOK", "PHOTO"];
  const EXAMPLES = ["a rainy detective story", "heist gone wrong", "feel-good 90s comedy", "space survival", "jazz for a late night"];

  let text = $state(page.url.searchParams.get("q") ?? "");
  let mode = $state(page.url.searchParams.get("mode") ?? "HYBRID");
  let kinds = $state(page.url.searchParams.getAll("kind"));
  let input = $state();

  const search = new SearchStore();
  let query = $derived(text.trim());
  let wanted = $derived({ text: query, mode, kinds: kinds.length ? kinds : null });
  let current = $derived($search.variables?.text === query && $search.variables?.mode === mode && JSON.stringify($search.variables?.kinds ?? null) === JSON.stringify(wanted.kinds));
  let ownResults = $derived(query.length >= 2 ? ($search.data?.search.edges ?? []).map((edge) => edge.node).filter((hit) => hit.work) : []);

  // Other servers' hits join as they answer, and page by their own cursors.
  let elsewhere = $state.raw([]);
  let asking = 0;
  // Well past the usual deadline: an idle server takes seconds to reload its
  // embedding model, and waiting costs nothing with this server's hits on screen.
  const SERVER_DEADLINE_MS = 20000;

  /** One page of a linked server's hits, and the cursor of the next, if any. */
  async function serverPage(server, variables) {
    const { search: { edges, pageInfo } } = await serverRequest(server, search.artifact.raw, variables, SERVER_DEADLINE_MS);
    return {
      hits: edges.filter((edge) => edge.node.work).map(({ node }) => ({ ...node, work: tagged([node.work], server)[0] })),
      after: pageInfo.hasNextPage ? pageInfo.endCursor : null,
    };
  }

  $effect(() => {
    const variables = wanted;
    const asked = connectedServers();
    const mine = ++asking;
    elsewhere = [];
    if (query.length < 2 || !asked.length) return;
    const timer = setTimeout(() => {
      asked.forEach((server, order) => {
        serverPage(server, variables).then((page) => {
          if (mine === asking) elsewhere = [...elsewhere, { server, order, ...page }].sort((a, b) => a.order - b.order);
        }, () => {});
      });
    }, 220);
    return () => clearTimeout(timer);
  });
  let results = $derived(mergeSearchHits([ownResults, ...elsewhere.map((answer) => answer.hits)]));
  let searched = $derived(query.length >= 2 && $search.data ? $search.variables?.text ?? "" : "");
  let loading = $derived(query.length >= 2 && ($search.fetching || !current));
  let error = $derived(query.length >= 2 && current ? failure($search) : "");
  let more = $state(false);
  let hasMore = $derived(current && ($search.pageInfo.hasNextPage || elsewhere.some((answer) => answer.after)));
  // What re-arms the sentinel while it stays in view. Cursors rather than a result
  // count: a page of duplicates adds no results, but there may be more behind it.
  let position = $derived([$search.pageInfo.endCursor, ...elsewhere.map((answer) => answer.after)].join());

  /** A server that fails partway is left with what it already gave. */
  async function moreFrom(answer, variables, mine) {
    const page = await serverPage(answer.server, { ...variables, after: answer.after }).catch(() => ({ hits: [], after: null }));
    if (mine !== asking) return;
    elsewhere = elsewhere.map((other) => (other.server.id === answer.server.id ? { ...other, hits: [...other.hits, ...page.hits], after: page.after } : other));
  }

  async function loadMore() {
    if (more || loading || !hasMore) return;
    more = true;
    await Promise.all([
      ...elsewhere.filter((answer) => answer.after).map((answer) => moreFrom(answer, wanted, asking)),
      $search.pageInfo.hasNextPage && attempt(() => nextPage(search)),
    ]);
    more = false;
  }

  /** A search's address, written the same way however it was reached. */
  function addressOf(text, mode, kinds) {
    const params = new URLSearchParams();
    if (text) params.set("q", text);
    if (mode !== "HYBRID") params.set("mode", mode);
    for (const kind of kinds) params.append("kind", kind);
    return params.size ? `?${params}` : "";
  }

  $effect(() => {
    const suffix = addressOf(query, mode, kinds);
    // Compared by meaning: a link spelling the same search differently (`%20`
    // for `+`, say) would otherwise be rewritten while it's still arriving,
    // which aborts the navigation.
    const shown = untrack(() => page.url.searchParams);
    if (suffix !== addressOf((shown.get("q") ?? "").trim(), shown.get("mode") ?? "HYBRID", shown.getAll("kind"))) goto(`/search${suffix}`, { replaceState: true, noScroll: true, keepFocus: true });

    if (query.length < 2) return;
    const variables = wanted;
    const timer = setTimeout(() => { fetchQuery(search, variables); }, 220);
    return () => clearTimeout(timer);
  });

  $effect(() => { input?.focus(); });

  // The viewer's own photos, and albums shared with them, in a section of their own.
  const photos = new PhotoFinder();
  let photosWanted = $derived(searchesPhotos() && (!kinds.length || kinds.includes("PHOTO")));
  $effect(() => {
    const next = query;
    if (!photosWanted) return;
    const timer = setTimeout(() => { void photos.find(next, { photos: 12, named: 6 }); }, 220);
    return () => clearTimeout(timer);
  });
  let photosShown = $derived(photosWanted && query.length >= 2 && photos.answered === query && (photos.hits.length > 0 || photos.collections.length > 0));
  let photosHref = $derived(`/photos/search?q=${encodeURIComponent(query)}`);
  async function openPhoto(hit) {
    await goto(photosHref);
    pushState("", { photo: hit.asset.workId });
  }

  const toggleKind = (kind) => (kinds = kinds.includes(kind) ? kinds.filter((item) => item !== kind) : [...kinds, kind]);
</script>

<svelte:head><title>{text ? `“${text}”` : "Search"} · NoFlex</title></svelte:head>

<div class="page full-bleed">
  <header class="head">
    <label class="box" class:busy={loading}>
      <MagnifyingGlass size={24} />
      <span class="sr-only">Search your libraries</span>
      <input bind:this={input} bind:value={text} placeholder="Titles, people, moods — or describe what you remember" autocomplete="off" spellcheck="false" enterkeyhint="search" />
      {#if loading}<span class="spinner"></span>{:else if text}<button class="icon-btn sm" aria-label="Clear search" onclick={() => { text = ""; input.focus(); }}><X size={16} /></button>{/if}
    </label>
    <div class="options">
      <ToggleGroup.Root type="single" bind:value={() => mode, (next) => { if (next) mode = next; }} class="modes" aria-label="Search method">
        {#each MODES as [value, label]}<ToggleGroup.Item {value} class="mode">{label}</ToggleGroup.Item>{/each}
      </ToggleGroup.Root>
      <div class="kinds" role="group" aria-label="Media types">
        {#each KINDS as kind}<button class="chip" class:on={kinds.includes(kind)} aria-pressed={kinds.includes(kind)} onclick={() => toggleKind(kind)}>{titleCase(kind)}</button>{/each}
      </div>
    </div>
  </header>

  {#if photosShown}
    <section class="photos fade-up" aria-label="Photos">
      <header>
        <h2>Photos</h2>
        {#if photos.hits.length}<a class="all" href={photosHref}>All matching photos<CaretRight size={15} /></a>{/if}
      </header>
      {#if photos.collections.length}
        <ul class="named">
          {#each photos.collections as hit (hit.kind + hit.id)}
            <li>
              <a class="chip outline" href={hit.href}>
                {#if hit.face}<FaceCover cover={hit.face} kind={hit.kind === "pet" ? "PET" : "FACE"} size={24} />{:else if hit.thumbUrl}<img src={mediaUrl(hit.thumbUrl)} alt="" />{/if}
                <span>{hit.name}</span><small>{kindLabel(hit)}</small>
              </a>
            </li>
          {/each}
        </ul>
      {/if}
      {#if photos.hits.length}
        <ul class="thumbs">
          {#each photos.hits as hit (hit.asset.workId)}
            <li><a href={photosHref} aria-label="Photo" onclick={(event) => { event.preventDefault(); void openPhoto(hit); }}><img src={mediaUrl(hit.asset.thumbUrl)} alt="" loading="lazy" /></a></li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}

  {#if error}
    <State kind="error" title="Search couldn’t finish" message={error} />
  {:else if text.trim().length < 2}
    <section class="prompt fade-up">
      <span class="glyph"><Sparkle size={26} /></span>
      <h2>Search the way you remember things.</h2>
      <p>Balanced search blends exact metadata with meaning, so a half-remembered plot still finds its film.</p>
      <div class="examples">{#each EXAMPLES as example}<button class="chip outline" onclick={() => (text = example)}>{example}</button>{/each}</div>
    </section>
  {:else if loading && !results.length}
    <div class="summary" aria-hidden="true"><div class="skeleton summary-skel"></div></div>
    <div class="poster-grid" aria-busy="true"><PosterSkeleton count={12} /></div>
  {:else if searched && !results.length}
    <State icon={MagnifyingGlass} title={photosShown ? "No titles match" : "No close matches"} message="Try fewer words, switch to “Meaning”, or clear the type filters." />
  {:else if results.length}
    <div class="summary"><h2>{results.length} {results.length === 1 ? "result" : "results"}</h2><span class="faint">for “{searched}”</span></div>
    <div class="poster-grid stagger" class:stale={loading}>
      {#each results as hit, index (hit.id)}
        <div class="hit" style:--i={index % 48}>
          <WorkCard work={hit.work} key="search:{hit.id}" />
          <span class="why" title="Matched on {hit.matchedFields.join(', ')}">{titleCase(hit.matchedFields[0])}</span>
        </div>
      {/each}
    </div>
    {#if hasMore}
      {#key position}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner"></span>{/if}</div>{/key}
    {/if}
  {/if}
</div>

<style>
  .sentinel { display: grid; place-items: center; height: 120px; }
  .photos { margin-bottom: 36px; }
  .photos header { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; margin-bottom: 12px; }
  .photos h2 { font-size: 1.1rem; }
  .all { display: inline-flex; align-items: center; gap: 4px; color: var(--accent); font-size: 0.88rem; font-weight: 600; }
  .named { display: flex; flex-wrap: wrap; gap: 8px; margin: 0 0 12px; padding: 0; list-style: none; }
  .named a { display: inline-flex; align-items: center; gap: 8px; height: 36px; padding: 0 12px 0 6px; }
  .named img { width: 24px; height: 24px; border-radius: 6px; object-fit: cover; }
  .named small { color: var(--text-3); font-size: 0.76rem; }
  /* As many as fit in one row (two on a phone); the rest are a click away. */
  .thumbs { display: grid; grid-template-columns: repeat(auto-fill, minmax(118px, 1fr)); grid-template-rows: auto; grid-auto-rows: 0; overflow: hidden; margin: 0 -3px; padding: 0; list-style: none; }
  .thumbs li { padding: 3px; }
  .thumbs a { display: block; border-radius: 10px; overflow: hidden; background: var(--surface-2); }
  .thumbs img { display: block; width: 100%; aspect-ratio: 1; object-fit: cover; transition: transform var(--t) var(--ease-out); }
  .thumbs a:hover img { transform: scale(1.04); }
  @media (max-width: 759px) { .thumbs { grid-template-columns: repeat(4, minmax(0, 1fr)); grid-template-rows: auto auto; } }
  .head { display: grid; gap: 16px; margin: 12px 0 36px; }
  .box { display: flex; align-items: center; gap: 14px; height: 66px; padding: 0 18px 0 22px; border-radius: 20px; background: rgb(255 255 255 / 0.05); border: 1px solid var(--line); color: var(--text-3); transition: border-color var(--t), background var(--t), box-shadow var(--t); }
  .box:focus-within { border-color: rgb(165 220 255 / 0.5); background: rgb(255 255 255 / 0.07); box-shadow: 0 0 0 5px rgb(165 220 255 / 0.1), var(--shadow-2); }
  .box input { flex: 1; min-width: 0; height: 100%; border: 0; outline: 0; background: none; font-size: clamp(1.05rem, 2vw, 1.3rem); color: var(--text); }
  .options { display: flex; flex-wrap: wrap; gap: 12px 18px; align-items: center; }
  .options :global(.modes) { display: inline-flex; padding: 4px; border-radius: 99px; background: var(--surface); border: 1px solid var(--line); }
  .options :global(.mode) { height: 32px; padding: 0 14px; border-radius: 99px; font-size: 0.86rem; font-weight: 600; color: var(--text-3); transition: background var(--t), color var(--t); }
  .options :global(.mode[data-state="on"]) { background: var(--surface-3); color: var(--text); }
  .kinds { display: flex; flex-wrap: wrap; gap: 6px; }
  .kinds .chip { cursor: pointer; transition: background var(--t), color var(--t); }
  .kinds .chip:hover { color: var(--text); }
  .kinds .chip.on { background: var(--accent-soft); color: var(--accent); }
  .prompt { display: grid; justify-items: center; text-align: center; gap: 12px; padding: 7vh 0; max-width: 560px; margin: 0 auto; }
  .glyph { display: grid; place-items: center; width: 60px; height: 60px; border-radius: 20px; background: var(--accent-soft); color: var(--accent); margin-bottom: 4px; }
  .prompt h2 { font-size: 1.5rem; }
  .prompt p { color: var(--text-2); }
  .examples { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin-top: 8px; }
  .examples .chip { height: 32px; cursor: pointer; transition: border-color var(--t), color var(--t); }
  .examples .chip:hover { border-color: var(--text-3); color: var(--text); }
  .summary { display: flex; align-items: baseline; gap: 10px; margin-bottom: 18px; }
  .summary h2 { font-size: 1.1rem; }
  .summary-skel { width: 180px; height: 18px; margin: 2px 0 3px; border-radius: 6px; }
  .stale { opacity: 0.6; transition: opacity var(--t); }
  .hit { display: grid; gap: 4px; }
  .why { padding: 0 2px; font-size: 0.74rem; color: var(--accent); opacity: 0.8; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
