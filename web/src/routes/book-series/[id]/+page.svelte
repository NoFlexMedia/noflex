<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Books from "phosphor-svelte/lib/Books";
  import Headphones from "phosphor-svelte/lib/Headphones";
  import { bookNumber, credited, names, positionValue, readFraction } from "$lib/books.js";
  import { failure, refetch } from "$lib/graphql.js";
  import { playTitle } from "$lib/workActions.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import WorkCard from "$components/WorkCard.svelte";

  let { data: route } = $props();
  let store = $derived(route.series);
  let tag = $derived($store.data?.tag);

  // The series in its own order, ebooks and audiobooks each their own run.
  let entries = $derived.by(() => {
    if (!tag) return [];
    return tag.works.nodes
      .map((work) => ({ work, position: work.bookSeries.find((place) => place.series.id === tag.id)?.position ?? null }))
      .sort((a, b) => positionValue(a.position) - positionValue(b.position) || a.work.title.localeCompare(b.work.title));
  });
  let runs = $derived([
    { kind: "BOOK", label: "Books", items: entries.filter((entry) => entry.work.kind === "BOOK") },
    { kind: "AUDIO_BOOK", label: "Audiobooks", items: entries.filter((entry) => entry.work.kind === "AUDIO_BOOK") },
  ].filter((run) => run.items.length));
  let authors = $derived.by(() => {
    const seen = new Map();
    for (const { work } of entries) for (const person of credited(work.credits, "Author")) seen.set(person.personId, person);
    return [...seen.values()];
  });
  /** Where to carry on: one partway through, else the first not yet finished. */
  function nextOf(items) {
    const started = items.find(({ work }) => !work.userData?.played && (readFraction(work.userData) != null || work.userData?.positionMs > 0));
    const next = started ?? items.find(({ work }) => !work.userData?.played);
    return next ? { ...next, started: !!started } : null;
  }
  let cover = $derived(entries[0]?.work);
  function verb(run, next) {
    const book = run.kind === "BOOK";
    if (next.started) return book ? "Continue reading" : "Continue listening";
    if (!run.items.some(({ work }) => work.userData?.played)) return book ? "Start reading" : "Start listening";
    return book ? "Read next" : "Listen next";
  }
</script>

<svelte:head><title>{tag?.display ?? "Series"} · NoFlex</title></svelte:head>

<div class="page series-page">
  {#if $store.fetching && !tag}
    <div class="poster-grid" aria-busy="true"><PosterSkeleton count={6} /></div>
  {:else if failure($store) && !tag}
    <State kind="error" title="Couldn’t open this series" message={failure($store)} action={() => refetch(store)} />
  {:else if !tag}
    <State icon={Books} title="This series isn’t here" message="It may have been removed, or its books are in a library you can’t open."><a class="btn sm" href="/browse/books?view=series">All series</a></State>
  {:else}
    <header class="head">
      {#if cover}<div class="lead" aria-hidden="true">{#each entries.slice(0, 4).reverse() as entry, n (entry.work.id)}<div class="sheet" style:--n={Math.min(entries.length, 4) - 1 - n}><Artwork work={entry.work} kind="poster" width={180} contain={entry.work.kind === "AUDIO_BOOK"} /></div>{/each}</div>{/if}
      <div class="titles">
        <p class="eyebrow">Series</p>
        <h1>{tag.display}</h1>
        <p class="sub">{entries.length === 1 ? "1 book" : `${entries.length} books`}{#if authors.length}{" by "}{#each authors as person, index (person.personId)}{index ? ", " : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}{/if}</p>
        <div class="actions">
          {#each runs as run (run.kind)}
            {@const next = nextOf(run.items)}
            {#if next}
              <button class="btn {run === runs[0] ? 'light' : 'glass'} lg" onclick={() => playTitle(next.work)}>
                {#if run.kind === "BOOK"}<BookOpen size={18} weight="fill" />{:else}<Headphones size={18} weight="fill" />{/if}
                {verb(run, next)}
                <span class="which">{bookNumber(next.position) || next.work.title}</span>
              </button>
            {/if}
          {/each}
        </div>
      </div>
    </header>

    {#each runs as run (run.kind)}
      <section class="section">
        {#if runs.length > 1}<div class="section-head"><h2>{run.label}</h2></div>{/if}
        <ol class="order stagger">
          {#each run.items as entry, index (entry.work.id)}
            <li style:--i={index}>
              <span class="number" class:done={entry.work.userData?.played}>{entry.position ? `Book ${entry.position}` : "Unnumbered"}</span>
              <WorkCard work={entry.work} key="series:{entry.work.id}" meta={names(credited(entry.work.credits, "Author"), 1) || String(entry.work.year ?? "")} />
              {#if entry.work.overview}<p class="blurb clamp-3">{entry.work.overview}</p>{/if}
            </li>
          {/each}
        </ol>
      </section>
    {/each}
  {/if}
</div>

<style>
  .series-page { padding-top: calc(var(--topbar-h) + clamp(20px, 5vh, 60px)); }
  .head { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: clamp(24px, 4vw, 56px); align-items: end; margin-bottom: 20px; }
  .lead { position: relative; width: clamp(150px, 18vw, 230px); aspect-ratio: 1 / 1.15; }
  .sheet { position: absolute; bottom: 0; left: calc(var(--n) * 10%); width: 72%; transform: rotate(calc(var(--n) * 4deg)); transform-origin: bottom left; border-radius: var(--r); box-shadow: 0 24px 50px -20px rgb(0 0 0 / 0.9), 0 0 0 1px rgb(255 255 255 / 0.06); }
  .sheet :global(.art) { border-radius: var(--r); }
  .titles { display: grid; gap: 10px; }
  h1 { font-size: clamp(2rem, 4.4vw, 3.6rem); font-weight: 750; letter-spacing: -0.04em; line-height: 1.02; text-wrap: balance; }
  .sub { color: var(--text-2); }
  .sub a { color: var(--text); font-weight: 600; }
  .sub a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .actions { display: flex; gap: 10px; flex-wrap: wrap; margin-top: 6px; }
  .which { font-weight: 500; opacity: 0.6; }
  .order { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(170px, 1fr)); gap: 30px 22px; }
  .order li { display: grid; gap: 8px; align-content: start; }
  .number { font-size: 0.74rem; letter-spacing: 0.08em; text-transform: uppercase; color: var(--accent); font-weight: 700; }
  .number.done { color: var(--text-3); }
  .blurb { color: var(--text-3); font-size: 0.82rem; line-height: 1.45; }
  @media (max-width: 759px) { .head { grid-template-columns: 1fr; } .order { grid-template-columns: repeat(2, minmax(0, 1fr)); } .series-page { padding-top: calc(var(--topbar-h) + 12px); } }
</style>
