<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Books from "phosphor-svelte/lib/Books";
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { BookShelfGroupsStore, BookShelfStore } from "$houdini";
  import { inview } from "$lib/actions/index.js";
  import { credited, names, seriesLine } from "$lib/books.js";
  import { failure, fetchQuery, nextPage, refetch } from "$lib/graphql.js";
  import { attempt } from "$lib/ui.svelte.js";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import Artwork from "$components/Artwork.svelte";

  /**
   * A category's or a library's books, by title, series or author, a page at
   * a time in the server's order. `scope` is `{ category }` or `{ library }`.
   */
  let { scope, title, eyebrow, audio = false, empty = null } = $props();

  // ---- views and orders, kept in the address ---------------------------------------
  let views = $derived([{ value: "books", label: audio ? "Audiobooks" : "Books" }, { value: "series", label: "Series" }, { value: "authors", label: "Authors" }]);
  const SORTS = [
    { value: "title", label: "Title", order: "TITLE_ASC" },
    { value: "author", label: "Author", order: "AUTHOR_ASC" },
    { value: "series", label: "Series", order: "SERIES_ASC" },
    { value: "added", label: "Recently added", order: "DATE_ADDED_DESC" },
    { value: "released", label: "Release date", order: "DATE_RELEASED_DESC" },
  ];
  let view = $derived(page.url.searchParams.get("view") ?? "books");
  let sort = $derived(page.url.searchParams.get("sort") ?? "title");
  function set(key, value, fallback) {
    const next = new URLSearchParams(page.url.searchParams);
    if (value === fallback) next.delete(key); else next.set(key, value);
    goto(`?${next}`, { replaceState: true, noScroll: true, keepFocus: true });
  }

  // ---- the books, or their authors or series, a page at a time ----------------------
  const shelf = new BookShelfStore();
  const grouped = new BookShelfGroupsStore();
  let variables = $derived({ category: scope.category ?? null, library: scope.library ?? null });
  $effect(() => {
    if (view === "books") fetchQuery(shelf, { ...variables, sort: (SORTS.find((item) => item.value === sort) ?? SORTS[0]).order });
    else fetchQuery(grouped, { ...variables, by: view === "series" ? "SERIES" : "AUTHOR" });
  });
  let store = $derived(view === "books" ? shelf : grouped);
  let books = $derived($shelf.data?.works.edges.map((edge) => edge.node) ?? []);
  let groups = $derived(($grouped.data?.bookGroups.edges ?? []).map((edge) => edge.node));
  let items = $derived(view === "books" ? books : groups);
  let loading = $derived(view === "books" ? $shelf.fetching : $grouped.fetching);
  let failed = $derived(view === "books" ? failure($shelf) : failure($grouped));
  let hasMore = $derived(view === "books" ? $shelf.pageInfo.hasNextPage : $grouped.pageInfo.hasNextPage);
  let more = $state(false);
  async function loadMore() {
    if (!hasMore || more || loading) return;
    more = true;
    await attempt(() => nextPage(store));
    more = false;
  }

  const authorsOf = (work) => credited(work.credits, "Author");
  const place = (work) => work.bookSeries?.[0] ?? null;
  function lineFor(work) {
    if (sort === "series" && place(work)) return seriesLine(place(work));
    return names(authorsOf(work), 1) || String(work.year ?? "");
  }
  function seriesAuthors(group) {
    const people = new Map();
    for (const work of group.works) for (const person of authorsOf(work)) people.set(person.personId, person);
    return [...people.values()];
  }
  const initial = (group) => group.sortName.charAt(0).toLocaleUpperCase();
  const count = (n) => (n === 1 ? (audio ? "1 audiobook" : "1 book") : `${n} ${audio ? "audiobooks" : "books"}`);
</script>

<div class="page full-bleed shelf">
  <header class="page-head">
    <div><p class="eyebrow">{eyebrow}</p><h1>{title}</h1></div>
    <div class="actions">
      <Segmented value={view} items={views} label="Show" onchange={(value) => set("view", value, "books")} />
      {#if view === "books"}<Select pill value={sort} items={SORTS} label="Sort" onchange={(value) => set("sort", value, "title")} />{/if}
    </div>
  </header>

  {#if failed && !items.length}
    <State kind="error" title="Couldn’t open this shelf" message={failed} action={() => refetch(store)} />
  {:else if loading && !items.length}
    {#if view === "authors"}<div class="authors" aria-busy="true">{#each Array(8) as _, index (index)}<div class="skeleton author-skel"></div>{/each}</div>
    {:else}<div class="poster-grid" aria-busy="true"><PosterSkeleton count={18} /></div>{/if}
  {:else if !items.length}
    {#if view === "series"}
      <State icon={Books} title="No series yet" message="Books join a series when their files or a metadata provider say which one they’re in." />
    {:else if view === "authors"}
      <State icon={UserCircle} title="No authors yet" message="Authors show once a book’s files or a metadata provider name them." />
    {:else if empty}{@render empty()}{:else}<State icon={Books} title="No books here yet" message="Check back after the next scan." />{/if}
  {:else if view === "series"}
    <div class="series-grid stagger" class:refreshing={loading}>
      {#each groups as group, index (group.id)}
        {@const people = seriesAuthors(group)}
        <a class="series-card" href="/book-series/{group.id}" style:--i={index % 48}>
          <div class="stack" class:audio>
            {#each group.works.slice(0, 3).reverse() as work, n (work.id)}
              <div class="sheet" style:--n={Math.min(group.works.length, 3) - 1 - n}><Artwork {work} kind="poster" width={160} contain={work.kind === "AUDIO_BOOK"} /></div>
            {/each}
          </div>
          <span class="caption"><strong>{group.sortName}</strong><small>{count(group.workCount)}{#if people.length}{" · "}{names(people, 1)}{/if}</small></span>
        </a>
      {/each}
    </div>
  {:else if view === "authors"}
    <ol class="authors" class:refreshing={loading}>
      {#each groups as author, index (author.id)}
        {#if index === 0 || initial(author) !== initial(groups[index - 1])}<li class="letter" aria-hidden="true">{initial(author)}</li>{/if}
        <li>
          <a class="author" href="/people/{author.id}">
            <span class="face"><UserCircle size={30} weight="light" /></span>
            <span class="who"><strong>{author.tag.display}</strong><small>{count(author.workCount)}</small></span>
            <span class="covers">{#each author.works as work (work.id)}<span class="mini"><Artwork {work} kind="poster" width={64} contain={work.kind === "AUDIO_BOOK"} /></span>{/each}</span>
          </a>
        </li>
      {/each}
    </ol>
  {:else}
    <div class="poster-grid stagger" class:refreshing={loading}>
      {#each books as work, index (work.id)}<div style:--i={index % 48}><WorkCard {work} key="shelf:{work.id}" meta={lineFor(work)} /></div>{/each}
    </div>
  {/if}
  {#if items.length && hasMore}
    <!-- A fresh observer per page: one still in view after a short page fires again. -->
    {#key items.length}<div class="sentinel" use:inview={{ callback: loadMore }}>{#if more}<span class="spinner"></span>{/if}</div>{/key}
  {:else if items.length > 24 && view === "books"}<p class="end">That’s everything — {count(items.length)}.</p>{/if}
</div>

<style>
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .end { text-align: center; color: var(--text-3); font-size: 0.86rem; padding: 40px 0 0; }
  .sentinel { display: grid; place-items: center; height: 120px; }
  .refreshing { opacity: 0.55; transition: opacity var(--t); }
  .author-skel { height: 64px; border-radius: var(--r); }
  .series-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(200px, 1fr)); gap: 34px 24px; }
  .series-card { display: grid; gap: 14px; }
  .stack { position: relative; aspect-ratio: 1 / 1.08; }
  .sheet { position: absolute; bottom: 0; left: calc(var(--n) * 13%); width: 68%; transform: rotate(calc(var(--n) * 4deg)) translateY(calc(var(--n) * -2%)); transform-origin: bottom left; transition: transform var(--t-lift) var(--ease-out); border-radius: var(--r); box-shadow: 0 14px 30px -14px rgb(0 0 0 / 0.9), 0 0 0 1px rgb(255 255 255 / 0.06); }
  .sheet :global(.art) { border-radius: var(--r); }
  .series-card:hover .sheet { transform: rotate(calc(var(--n) * 7deg)) translateY(calc(var(--n) * -4% - 4px)); }
  .series-card:active .stack { scale: var(--press); }
  .caption { display: grid; gap: 2px; }
  .caption strong { font-weight: 650; font-size: 0.95rem; }
  .caption small { color: var(--text-3); font-size: 0.82rem; }
  .authors { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-width: 960px; }
  .letter { padding: 18px 12px 6px; color: var(--text-3); font-size: 0.78rem; font-weight: 750; letter-spacing: 0.12em; }
  .author { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 14px; padding: 10px 12px; border-radius: var(--r); transition: background var(--t), transform var(--t-release) var(--ease-spring); }
  .author:hover { background: var(--surface); }
  .author:active { transform: scale(0.995); }
  .face { display: grid; place-items: center; width: 44px; height: 44px; border-radius: 50%; background: var(--surface-2); color: var(--text-3); }
  .who { display: grid; min-width: 0; }
  .who strong { font-weight: 620; }
  .who small { color: var(--text-3); font-size: 0.82rem; }
  .covers { display: flex; }
  .mini { width: 40px; margin-left: -12px; border-radius: 6px; overflow: hidden; box-shadow: -4px 0 10px -4px rgb(0 0 0 / 0.8); }
  .mini :global(.art) { border-radius: 6px; }
  @media (max-width: 759px) { .series-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 26px 16px; } .covers { display: none; } }
</style>
