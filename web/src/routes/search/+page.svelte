<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  const outsideHistory = new Map();
</script>

<script>
  import { kindLabel as workKindLabel } from "$lib/books.js";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import X from "phosphor-svelte/lib/X";
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import Compass from "phosphor-svelte/lib/Compass";
  import FunnelSimple from "phosphor-svelte/lib/FunnelSimple";
  import { afterNavigate, beforeNavigate, goto, pushState } from "$app/navigation";
  import { page } from "$app/state";
  import { tick, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { ToggleGroup } from "bits-ui";
  import { CachePolicy, DiscoverSearchStore, DiscoverStore, SearchPlaylistsStore, SearchStore } from "$houdini";
  import { inview } from "$lib/actions/index.js";
  import { mergeSearchHits } from "$lib/merge.js";
  import { connectedServers, serverRequest, servers, tagged } from "$lib/servers.svelte.js";
  import { request } from "$lib/graphql.js";
  import { kindLabel, PhotoFinder, searchesPhotos } from "$lib/photos/find.svelte.js";
  import { discovery, distinctTitles, itemKey } from "$lib/requests.svelte.js";
  import { exactYear, filtersFor, meaningMatch, outsideKinds } from "$lib/searchScope.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import FaceCover from "$components/photos/FaceCover.svelte";
  import PlaylistCard from "$components/music/browse/PlaylistCard.svelte";
  import DiscoverCard from "$components/discover/DiscoverCard.svelte";
  import Badge from "$components/ui/Badge.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  const MODES = [["HYBRID", "Balanced"], ["LEXICAL", "Exact words"], ["VECTOR", "Meaning"]];
  const KINDS = ["MOVIE", "SERIES", "EPISODE", "ALBUM", "TRACK", "ARTIST", "BOOK", "AUDIO_BOOK", "PHOTO"];
  const EXAMPLES = ["a rainy detective story", "heist gone wrong", "feel-good 90s comedy", "space survival", "jazz for a late night"];

  function readAddress(params) {
    const mode = params.get("mode");
    const id = params.get("library");
    return {
      text: params.get("q") ?? "",
      mode: MODES.some(([value]) => value === mode) ? mode : "HYBRID",
      kinds: KINDS.filter((kind) => params.getAll("kind").includes(kind)),
      library: id ? { id, server: params.get("libraryServer") || null } : null,
      year: exactYear(params.get("year")),
    };
  }

  /** Outside-search intent never goes in a shareable address. */
  function addressOf({ text, mode, kinds, library, year }) {
    const params = new URLSearchParams();
    if (text.trim()) params.set("q", text.trim());
    if (mode !== "HYBRID") params.set("mode", mode);
    for (const kind of kinds) params.append("kind", kind);
    if (library) {
      params.set("library", library.id);
      if (library.server) params.set("libraryServer", library.server);
    }
    if (year != null) params.set("year", String(year));
    return params.size ? `?${params}` : "";
  }

  let form = $state.raw(readAddress(page.url.searchParams));
  let { text, mode, kinds, library, year } = $derived(form);
  let input = $state();
  let query = $derived(text.trim());
  let address = $derived(addressOf(form));
  let writing;
  function syncAddress(suffix) {
    if (writing?.suffix === suffix) return writing.done;
    if (!writing && suffix === addressOf(readAddress(page.url.searchParams))) return Promise.resolve();
    const write = { suffix, done: goto(`/search${suffix}`, { replaceState: true, noScroll: true, keepFocus: true }) };
    writing = write;
    return write.done.finally(() => { if (writing === write) writing = undefined; });
  }
  $effect(() => { const suffix = address; untrack(() => { void syncAddress(suffix); }); });

  afterNavigate(({ to }) => {
    if (to?.url.pathname !== "/search") return;
    const next = readAddress(to.url.searchParams);
    const suffix = addressOf(next);
    if (suffix !== writing?.suffix && suffix !== address) form = next;
  });

  function change(change) {
    const next = { ...form, ...change };
    if (addressOf(next) !== address) {
      requested++;
      outsideReply = null;
      outsideHistory.clear();
    }
    form = next;
  }

  const search = new SearchStore();
  let linked = $derived(connectedServers());
  let sources = $derived.by(() => [null, ...linked].flatMap((server, order) => {
    const filters = filtersFor(server?.id ?? null, library, year);
    return filters === undefined ? [] : [{ server, order, filters }];
  }));
  let scope = $derived(`${address}:${JSON.stringify(sources.map(({ server }) => server && [server.id, server.origin]))}`);
  let batch = $state.raw(null);
  let answers = $state.raw([]);
  let pending = $state(0);
  let error = $state("");
  let more = $state(false);
  let moreError = $state(false);
  let retries = $state(0);
  let current = $derived(batch?.scope === scope && batch?.viewer === app.viewer);
  let results = $derived(current ? mergeSearchHits(answers.map((answer) => answer.hits)) : []);
  let loading = $derived(query.length >= 2 && (!current || (!results.length && pending > 0)));
  let hasMore = $derived(current && answers.some((answer) => answer.after));
  // A page of duplicates can advance a cursor without adding any visible cards.
  let position = $derived(JSON.stringify(answers.map(({ order, after }) => [order, after])));
  // An idle linked server can take seconds to reload its embedding model, and
  // gives a search 30 s for it.
  const SERVER_DEADLINE_MS = 35000;
  const messageOf = (cause) => cause instanceof Error ? cause.message : String(cause);

  async function serverPage(source, variables) {
    const { server, filters } = source;
    const input = { ...variables, filters };
    // A SearchHit's ID is its work ID, but its reasons and score belong to this query.
    const data = server
      ? await serverRequest(server, search.artifact.raw, input, SERVER_DEADLINE_MS)
      : await request(search, input, { policy: CachePolicy.NoCache, metadata: { ownServer: true } });
    const { edges, pageInfo } = data.search;
    return {
      ...source,
      hits: edges.filter(({ node }) => node.work).map(({ node }) => server ? { ...node, work: tagged([node.work], server)[0] } : node),
      after: pageInfo.hasNextPage ? pageInfo.endCursor : null,
    };
  }

  $effect(() => {
    const asked = { scope, viewer: app.viewer, variables: { text: query, mode, kinds: kinds.length ? [...kinds] : null } };
    const targets = sources;
    retries;
    batch = asked;
    answers = [];
    pending = query.length >= 2 ? targets.length : 0;
    error = "";
    more = moreError = false;
    if (query.length < 2 || !targets.length) return;
    const timer = setTimeout(() => {
      for (const target of targets) serverPage(target, asked.variables).then((answer) => {
        if (stillAsking(asked)) answers = [...answers, answer].sort((a, b) => a.order - b.order);
      }, (cause) => {
        if (stillAsking(asked) && (!target.server || targets.length === 1)) error = messageOf(cause);
      }).finally(() => { if (stillAsking(asked)) pending--; });
    }, 220);
    return () => { clearTimeout(timer); if (batch === asked) batch = null; };
  });

  const stillAsking = (asked) => batch === asked && asked.scope === scope && asked.viewer === app.viewer;

  async function loadMore() {
    if (more || !hasMore) return;
    const asked = batch;
    more = true;
    moreError = false;
    await Promise.all(answers.filter((answer) => answer.after).map(async (answer) => {
      try {
        const next = await serverPage(answer, { ...asked.variables, after: answer.after });
        if (stillAsking(asked)) answers = answers.map((other) => other === answer ? { ...next, hits: [...answer.hits, ...next.hits] } : other);
      } catch {
        if (stillAsking(asked)) moreError = true;
      }
    }));
    if (stillAsking(asked)) more = false;
  }

  // The viewer's own photos, and albums shared with them, in a section of their own.
  const photos = new PhotoFinder();
  let photosWanted = $derived(searchesPhotos() && !library && year == null && (!kinds.length || kinds.includes("PHOTO")));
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

  // The viewer's playlists and those shared with them, in a group of their own.
  let playlistsWanted = $derived(!servers.active && !library && year == null && !kinds.length && app.categories.some((row) => row.category === "MUSIC"));
  let playlistHits = $state.raw({ query: "", list: [] });
  $effect(() => {
    const next = query;
    if (!playlistsWanted || next.length < 2) return;
    let stale = false;
    const timer = setTimeout(() => {
      request(new SearchPlaylistsStore(), { text: next }).then(
        (data) => { if (!stale) playlistHits = { query: next, list: data.searchPlaylists }; },
        () => { if (!stale) playlistHits = { query: next, list: [] }; },
      );
    }, 220);
    return () => { stale = true; clearTimeout(timer); };
  });
  let playlistsShown = $derived(playlistsWanted && query.length >= 2 && playlistHits.query === query && playlistHits.list.length > 0);

  const phone = new MediaQuery("max-width: 759px");
  let filterOpen = $state(false);
  let draftKinds = $state.raw([]);
  let draftLibrary = $state("");
  let draftYear = $state("");
  let filterCount = $derived(Number(!!kinds.length) + Number(!!library) + Number(year != null));
  const libraryKey = ({ id, server }) => JSON.stringify([server, id]);
  let libraries = $derived([
    { name: linked.length ? app.server?.name ?? "This server" : "Libraries", items: app.libraries.map(({ id, name }) => ({ id, name, server: null })) },
    ...linked.map((server) => ({ name: server.name, items: (servers.libraries[server.id]?.items ?? []).map(({ id, name }) => ({ id, name, server: server.id })) })),
  ]);
  let chosenLibrary = $derived(library && libraries.flatMap((group) => group.items).find((item) => libraryKey(item) === libraryKey(library)));
  let filterSummary = $derived([kinds.length ? kinds.map(workKindLabel).join(", ") : "", library ? chosenLibrary?.name ?? "Selected library" : "", year].filter(Boolean).join(" · "));
  let yearInvalid = $derived(!!draftYear.trim() && exactYear(draftYear.trim()) == null);

  function editFilters() {
    draftKinds = [...kinds];
    draftLibrary = library ? libraryKey(library) : "";
    draftYear = year == null ? "" : String(year);
  }

  function applyFilters(event) {
    event.preventDefault();
    if (yearInvalid) return;
    const selected = libraries.flatMap((group) => group.items).find((item) => libraryKey(item) === draftLibrary);
    change({ kinds: KINDS.filter((kind) => draftKinds.includes(kind)), library: selected ? { id: selected.id, server: selected.server } : null, year: exactYear(draftYear.trim()) });
    filterOpen = false;
  }

  let catalogScope = $derived(outsideKinds(kinds));
  let outsideAvailable = $derived(discovery.enabled && query.length >= 2 && (catalogScope.movies || catalogScope.series));
  let outsideKey = $derived(outsideAvailable ? page.state.outsideSearch : undefined);
  let outsideReply = $state.raw(null);
  let entry = $derived(outsideKey ? (outsideReply?.key === outsideKey ? outsideReply : outsideHistory.get(outsideKey)) : null);
  let outside = $derived(entry?.viewer === app.viewer && entry?.address === address ? entry : null);
  let outsideButton = $state();
  let outsideHeading = $state();
  let opening = $state(false);
  let restoreLibraryFocus = false;
  let requested = 0;
  $effect(() => () => { requested++; });

  async function openOutside() {
    if (opening || !outsideAvailable || outsideKey) return;
    const suffix = address;
    const viewer = app.viewer;
    opening = true;
    try {
      await syncAddress(suffix);
      if (!outsideAvailable || suffix !== address || viewer !== app.viewer || page.url.pathname !== "/search") return;
      const key = `${Date.now()}-${Math.random()}`;
      pushState("", { ...page.state, outsideSearch: key });
      void runOutside(key);
    } finally {
      opening = false;
    }
  }

  async function runOutside(key) {
    if (!key || !outsideAvailable || outside?.status === "loading") return;
    outsideHeading?.focus({ preventScroll: true });
    const asked = { key, address, viewer: app.viewer };
    const text = query;
    const { movies, series } = catalogScope;
    const mine = ++requested;
    outsideReply = { ...asked, status: "loading" };
    const current = () => mine === requested && key === outsideKey && asked.address === address && asked.viewer === app.viewer;
    let reply;
    try {
      const options = { metadata: { ownServer: true } };
      const lists = [];
      if (movies && series) {
        const data = await request(new DiscoverSearchStore(), { query: text }, options);
        lists.push(data.movies.items, data.series.items);
      } else {
        const data = await request(new DiscoverStore(), { kind: movies ? "MOVIE" : "SERIES", list: "SEARCH", input: { query: text }, page: 1 }, options);
        lists.push(data.discover.items);
      }
      const merged = [];
      for (let i = 0; i < Math.max(...lists.map((list) => list.length)); i++) for (const list of lists) if (list[i] && !list[i].work) merged.push(list[i]);
      reply = { ...asked, status: "ready", items: distinctTitles(merged).slice(0, 18), focus: null };
    } catch (cause) {
      reply = { ...asked, status: "error", message: messageOf(cause) };
    }
    if (!current()) return;
    outsideReply = reply;
    outsideHistory.set(key, reply);
    if (outsideHistory.size > 8) outsideHistory.delete(outsideHistory.keys().next().value);
  }

  beforeNavigate(() => {
    if (outside?.status !== "ready") return;
    outside.focus = document.activeElement?.closest("[data-outside-card]")?.getAttribute("data-outside-card");
  });

  $effect(() => {
    const key = outsideKey;
    if (key) {
      restoreLibraryFocus = true;
      void tick().then(() => {
        if (outsideKey !== key) return;
        const card = [...document.querySelectorAll("[data-outside-card]")].find((node) => node.getAttribute("data-outside-card") === outside?.focus);
        if (card?.querySelector("a")) card.querySelector("a").focus({ preventScroll: true });
        else outsideHeading?.focus({ preventScroll: true });
      });
    } else if (restoreLibraryFocus) {
      restoreLibraryFocus = false;
      requested++;
      if (untrack(() => outsideReply?.status === "loading")) outsideReply = null;
      void tick().then(() => { if (!outsideKey) (outsideButton ?? input)?.focus({ preventScroll: true }); });
    } else {
      void tick().then(() => { if (!outsideKey) input?.focus({ preventScroll: true }); });
    }
  });
</script>

<svelte:head><title>{text ? `“${text}”` : "Search"} · NoFlex</title></svelte:head>

<div class="page full-bleed">
  {#if outsideKey}
    <section aria-labelledby="outside-heading">
      <header class="outside-head">
        <button class="btn sm ghost" onclick={() => history.back()}><ArrowLeft size={16} /> Back to library results</button>
        <div>
          <h1 id="outside-heading" bind:this={outsideHeading} tabindex="-1">Not in your library</h1>
          <p class="faint">{catalogScope.movies && catalogScope.series ? "Films and series" : catalogScope.movies ? "Films" : "Series"} for “{query}”</p>
        </div>
        {#if library || year != null}<p class="filter-summary">Library and year filters only apply to library results.</p>{/if}
      </header>
      {#if outside?.status === "loading"}
        <p class="sr-only" role="status">Searching outside your library…</p>
        <div class="poster-grid" aria-busy="true"><PosterSkeleton count={6} /></div>
      {:else if outside?.status === "error"}
        <State compact kind="error" title="Outside search couldn’t finish" message={outside.message} action={() => runOutside(outsideKey)} />
      {:else if !outside}
        <State compact icon={Compass} title="Outside results are no longer available" message="Search again to look outside your library." action={() => runOutside(outsideKey)} actionLabel="Search outside your library" />
      {:else if !outside.items.length}
        <State compact icon={MagnifyingGlass} title="No matches outside your library" message="Go back to try different words or media types." />
      {:else}
        <div class="poster-grid stagger">
          {#each outside.items as item, index (itemKey(item))}<div style:--i={index} data-outside-card={itemKey(item)}><DiscoverCard {item} key="outside:{itemKey(item)}" /></div>{/each}
        </div>
      {/if}
    </section>
  {:else}
    <header class="head">
      <div class="box">
        <MagnifyingGlass size={24} />
        <input bind:this={input} value={text} oninput={(event) => change({ text: event.currentTarget.value })} aria-label="Search your libraries" placeholder="Titles, people, moods — or describe what you remember" autocomplete="off" spellcheck="false" enterkeyhint="search" />
        {#if text}<button class="icon-btn sm" type="button" aria-label="Clear search" onclick={() => { change({ text: "" }); input.focus(); }}><X size={16} /></button>{/if}
        <VoiceButton value={text} ontext={(next) => change({ text: next })} label="Search your libraries" />
      </div>
      <div class="options">
        <ToggleGroup.Root type="single" value={mode} onValueChange={(next) => { if (next) change({ mode: next }); }} class="modes" aria-label="Search method">
          {#each MODES as [value, label]}<ToggleGroup.Item {value} class="mode">{label}</ToggleGroup.Item>{/each}
        </ToggleGroup.Root>
        <Dialog bind:open={filterOpen} title="Filters" description="Narrow your library results." variant={phone.current ? "bottom" : "sheet"} width={440}>
          {#snippet trigger(props)}
            <button {...props} class="btn sm outline" aria-label={filterCount ? `Filters, ${filterCount} active` : "Filters"} onclick={(event) => { editFilters(); props.onclick?.(event); }}>
              <FunnelSimple size={16} /> Filters {#if filterCount}<Badge count={filterCount} />{/if}
            </button>
          {/snippet}
          <form class="filter-form" onsubmit={applyFilters}>
            <fieldset>
              <legend>Media type</legend>
              <div class="chips">
                {#each KINDS as kind}<Chip label={workKindLabel(kind)} size="regular" selected={draftKinds.includes(kind)} onclick={() => { draftKinds = draftKinds.includes(kind) ? draftKinds.filter((item) => item !== kind) : [...draftKinds, kind]; }} />{/each}
              </div>
            </fieldset>
            <label class="field">Library
              <select class="input" bind:value={draftLibrary}>
                <option value="">All libraries</option>
                {#each libraries as group}
                  {#if group.items.length}
                    <optgroup label={group.name}>
                      {#each group.items as item (item.id)}<option value={libraryKey(item)}>{item.name}</option>{/each}
                    </optgroup>
                  {/if}
                {/each}
              </select>
            </label>
            <label class="field">Year
              <input class="input" bind:value={draftYear} type="text" inputmode="numeric" placeholder="Any year" maxlength="4" aria-invalid={yearInvalid} aria-describedby={yearInvalid ? "search-year-error" : undefined} />
              {#if yearInvalid}<span id="search-year-error">Enter a four-digit year.</span>{/if}
            </label>
            <div class="filter-actions">
              <button class="btn ghost" type="button" onclick={() => { draftKinds = []; draftLibrary = ""; draftYear = ""; }}>Clear all</button>
              <button class="btn primary" type="submit" disabled={yearInvalid}>Apply filters</button>
            </div>
          </form>
        </Dialog>
        {#if filterSummary}<p class="filter-summary" title={filterSummary}>{filterSummary}</p>{/if}
      </div>
    </header>

    {#if query.length >= 2}
      <div class="results-head">
        <div class="summary">
          <h1>Library results</h1>
          {#if results.length}<span class="faint">{results.length} {results.length === 1 ? "match" : "matches"}</span>{/if}
        </div>
        {#if outsideAvailable}
          <button class="btn sm outline" type="button" bind:this={outsideButton} aria-disabled={opening} onclick={openOutside}><Compass size={16} /> Search outside your library</button>
        {/if}
      </div>
    {/if}

    {#if photosShown}
      <section class="photos fade-up" aria-label="Photos">
        <header>
          <h2>Photos</h2>
          {#if photos.hits.length}<a class="all" href={photosHref}>All matching photos<CaretRight size={15} /></a>{/if}
        </header>
        {#if photos.collections.length}
          <ul class="named">
            {#each photos.collections as hit (`${hit.kind}:${hit.id}`)}
              <li>
                <Chip label={hit.name} detail={kindLabel(hit)} look="outline" size="regular" href={hit.href}>
                  {#snippet leading()}{#if hit.face}<FaceCover cover={hit.face} kind={hit.kind === "pet" ? "PET" : "FACE"} size={18} />{:else if hit.thumbUrl}<img src={mediaUrl(hit.thumbUrl)} alt="" />{/if}{/snippet}
                </Chip>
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

    {#if playlistsShown}
      <section class="playlists fade-up" aria-labelledby="playlists-heading">
        <header><h2 id="playlists-heading">Playlists</h2></header>
        <div class="playlist-row">{#each playlistHits.list as playlist (playlist.id)}<PlaylistCard {playlist} />{/each}</div>
      </section>
    {/if}

    {#if query.length < 2}
      <section class="prompt fade-up">
        <span class="glyph"><MagnifyingGlass size={26} /></span>
        <h1>Search the way you remember things.</h1>
        <p>Try a title, a person, or describe what it’s about.</p>
        <div class="examples">{#each EXAMPLES as example}<Chip label={example} look="outline" size="regular" onclick={() => change({ text: example })} />{/each}</div>
      </section>
    {:else if loading}
      <div class="poster-grid" aria-busy="true"><PosterSkeleton count={12} /></div>
    {:else if error && !results.length}
      <State compact kind="error" title="Search couldn’t finish" message={error} action={() => retries++} />
    {:else if !results.length}
      {#if !sources.length}
        <State icon={FunnelSimple} title="This library isn’t available" message="Choose another library in Filters, or search all libraries." />
      {:else}
        <State icon={MagnifyingGlass} title={photosShown || playlistsShown ? "No titles match" : "No matches in your library"} message={filterCount ? "Try different words or loosen your filters." : "Try fewer words or describe what you remember."} />
      {/if}
    {/if}
    {#if results.length}
      {#if error}<p class="partial" role="status">This server couldn’t finish searching. Showing matches from linked servers.</p>{/if}
      <div class="poster-grid stagger">
        {#each results as hit, index (hit.id)}
          <div style:--i={index % 48}>
            <WorkCard work={hit.work} key="search:{hit.id}" match={meaningMatch(mode, hit.matchedFields) ? "Meaning match" : null} />
          </div>
        {/each}
      </div>
      {#if moreError}
        <div class="sentinel"><button class="btn sm outline" onclick={loadMore}>Retry loading more</button></div>
      {:else if hasMore}
        {#key position}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner" aria-label="Loading more results"></span>{/if}</div>{/key}
      {/if}
    {/if}
  {/if}
</div>

<style>
  .sentinel { display: grid; place-items: center; height: 120px; }
  .outside-head { display: grid; justify-items: start; gap: 12px; margin: 12px 0 26px; }
  .outside-head h1 { font-size: clamp(1.45rem, 3vw, 2rem); }
  .outside-head h1:focus { outline: none; }
  .outside-head p { overflow-wrap: anywhere; }
  .photos { margin-bottom: 36px; }
  .playlists { margin-bottom: 36px; }
  .playlists h2 { font-size: 1.1rem; margin-bottom: 12px; }
  .playlist-row { display: grid; grid-template-columns: repeat(auto-fill, minmax(clamp(120px, 13vw, 160px), 1fr)); gap: 16px 12px; }
  .photos header { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; margin-bottom: 12px; }
  .photos h2 { font-size: 1.1rem; }
  .all { display: inline-flex; align-items: center; gap: 4px; color: var(--accent); font-size: 0.88rem; font-weight: 600; }
  .named { display: flex; flex-wrap: wrap; gap: 8px; margin: 0 0 12px; padding: 0; list-style: none; }
  .named img { width: 18px; height: 18px; flex: none; border-radius: 4px; object-fit: cover; }
  /* As many as fit in one row (two on a phone); the rest are a click away. */
  .thumbs { display: grid; grid-template-columns: repeat(auto-fill, minmax(118px, 1fr)); grid-template-rows: auto; grid-auto-rows: 0; overflow: hidden; margin: 0 -3px; padding: 0; list-style: none; }
  .thumbs li { padding: 3px; }
  .thumbs a { display: block; border-radius: 10px; overflow: hidden; background: var(--surface-2); }
  .thumbs img { display: block; width: 100%; aspect-ratio: 1; object-fit: cover; transition: transform var(--t) var(--ease-out); }
  .thumbs a:hover img { transform: scale(1.04); }
  @media (max-width: 759px) { .thumbs { grid-template-columns: repeat(4, minmax(0, 1fr)); grid-template-rows: auto auto; } }
  .head { display: grid; gap: 14px; margin: 12px 0 26px; }
  .box { display: flex; align-items: center; gap: 14px; height: 66px; padding: 0 18px 0 22px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); color: var(--text-3); transition: border-color var(--t), background var(--t), box-shadow var(--t); }
  .box:focus-within { border-color: var(--focus); background: var(--surface-2); box-shadow: var(--shadow-2); }
  .box input { flex: 1; min-width: 0; height: 100%; border: 0; outline: 0; background: none; font-size: clamp(1.05rem, 2vw, 1.3rem); color: var(--text); }
  .options { display: flex; flex-wrap: wrap; gap: 8px 14px; align-items: center; }
  .options :global(.modes) { display: inline-flex; padding: 4px; border-radius: 99px; background: var(--surface); border: 1px solid var(--line); }
  .options :global(.mode) { height: 32px; padding: 0 clamp(8px, 1.1vw, 14px); border-radius: 99px; font-size: 0.86rem; font-weight: 600; color: var(--text-3); transition: background var(--t), color var(--t); }
  .options :global(.mode[data-state="on"]) { background: var(--surface-3); color: var(--text); }
  .filter-summary { min-width: 0; max-width: 100%; color: var(--text-2); font-size: 0.84rem; }
  .options .filter-summary { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .filter-form { display: grid; gap: 20px; padding-inline: 4px; }
  .filter-form fieldset { min-width: 0; border: 0; padding: 0; margin: 0; }
  .filter-form legend { margin-bottom: 8px; color: var(--text-2); font-size: 0.84rem; font-weight: 550; }
  .filter-form .chips { display: flex; flex-wrap: wrap; gap: 8px; }
  .filter-form [aria-invalid="true"] { border-color: var(--danger); }
  #search-year-error { color: var(--danger); }
  .filter-actions { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 8px; }
  @media (max-width: 759px) {
    .box { height: 54px; gap: 10px; padding-inline: 14px; }
    .options .filter-summary { flex: 1 0 100%; }
    .filter-form { padding-inline: 12px; }
    .results-head > .btn { min-height: 40px; }
  }
  .prompt { display: grid; justify-items: center; text-align: center; gap: 12px; padding: 7vh 0; max-width: 560px; margin: 0 auto; }
  .glyph { display: grid; place-items: center; width: 60px; height: 60px; border-radius: 20px; background: var(--accent-soft); color: var(--accent); margin-bottom: 4px; }
  .prompt h1 { font-size: 1.5rem; }
  .prompt p { color: var(--text-2); }
  .examples { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin-top: 8px; }
  .results-head { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 8px 16px; margin-bottom: 18px; }
  .summary { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; }
  .summary h1 { font-size: 1.12rem; }
  .summary span, .partial { font-size: 0.86rem; }
  .partial { color: var(--text-2); margin-bottom: 12px; }
</style>
