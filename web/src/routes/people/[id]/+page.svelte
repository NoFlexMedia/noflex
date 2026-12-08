<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import { page } from "$app/state";
  import { DiscoverPersonStore, PersonTagStore } from "$houdini";
  import { date } from "$lib/format.js";
  import { request } from "$lib/graphql.js";
  import { credits, discovery, distinctTitles, ensureCredits, idInputs, itemKey, personAddress } from "$lib/requests.svelte.js";
  import PosterSkeleton from "$components/PosterSkeleton.svelte";
  import State from "$components/State.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import Attributions from "$components/detail/Attributions.svelte";
  import Face from "$components/detail/Face.svelte";
  import DiscoverCard from "$components/discover/DiscoverCard.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  // A library person is their tag; one from a provider's cast is `{namespace}:{value}` (`personHref`).
  let id = $derived(page.params.id);
  let external = $derived(personAddress(id));

  let tag = $state.raw(null);
  let person = $state.raw(null);
  let loading = $state(true);
  let error = $state("");
  let show = $state("all");
  let expanded = $state(false);

  $effect(() => {
    const asked = id;
    const outside = external;
    tag = null; person = null; error = ""; loading = true; show = "all";
    (async () => {
      try {
        const found = outside ? null : (await request(new PersonTagStore(), { id: asked })).tag;
        if (asked !== id) return;
        tag = found;
        // Their work beyond the library is Discover's to tell, by every id the library keeps for them.
        const ids = outside ? [outside] : idInputs(found?.person?.externalIds);
        if (ids.length && discovery.enabled) {
          ensureCredits();
          const data = await request(new DiscoverPersonStore(), { ids });
          if (asked === id) person = data;
        }
      } catch (cause) {
        if (asked === id) error = cause.message;
      } finally {
        if (asked === id) loading = false;
      }
    })();
  });

  let libraryWorks = $derived((tag?.works.edges ?? []).map((edge) => edge.node).filter((work) => ["MOVIE", "SERIES"].includes(work.kind) || !person));
  // The provider's credits, newest first; titles without a year at the top, as they're still to come.
  let filmography = $derived.by(() => {
    if (!person) return [];
    return distinctTitles([...person.movies.items, ...person.series.items]).sort((a, b) => (b.year ?? 9999) - (a.year ?? 9999));
  });
  let held = $derived(filmography.filter((item) => item.work).length);
  let shown = $derived(filmography.filter((item) => show === "all" || (show === "here") === !!item.work));
  let details = $derived(person?.discoverPerson);
  // Who they are is what the library keeps for a library person, so it stays when providers go;
  // Discover tells only of someone the library doesn't hold.
  let about = $derived(tag ? { biography: tag.person?.biography, born: tag.person?.born, died: tag.person?.died, birthplace: tag.person?.birthplace } : { biography: details?.biography, born: details?.birthday, died: details?.deathday, birthplace: details?.placeOfBirth });
  let name = $derived(tag?.display ?? details?.person.name ?? "");
  // The library's own photo first, so it shows without Discover; Discover's only when there's none.
  let face = $derived({ name: name || "?", photo: tag?.person?.photo ?? (details?.person.photoUrl ? { kind: "PRIMARY", url: details.person.photoUrl } : null) });
  let life = $derived([details?.knownFor, about.born ? `Born ${day(about.born)}${about.birthplace ? ` in ${about.birthplace}` : ""}` : "", about.died ? `Died ${day(about.died)}` : ""].filter(Boolean));
  // `YYYY`, `YYYY-MM` or `YYYY-MM-DD`: show only as much as is known. A bare date parses as UTC
  // midnight, so it's shown in UTC too, or it lands a day early west of Greenwich.
  function day(text) {
    const parts = text.split("-").length;
    return parts >= 3 ? date(text, { dateStyle: "long", timeZone: "UTC" }) : parts === 2 ? date(`${text}-01`, { month: "long", year: "numeric", timeZone: "UTC" }) : text;
  }
  let provider = $derived(person?.movies.items[0]?.provider ?? person?.series.items[0]?.provider);
</script>

<svelte:head><title>{name || "Person"} · NoFlex</title></svelte:head>

<div class="page">
  {#if loading && !tag && !person}
    <header class="who" aria-hidden="true"><span class="skeleton face-skel"></span><div class="lines"><span class="skeleton l1"></span><span class="skeleton l2"></span></div></header>
    <div class="poster-grid"><PosterSkeleton count={12} /></div>
  {:else if error && !tag && !person}
    <State kind="error" title="Couldn’t open this person" message={error} />
  {:else if !tag && !person}
    <State icon={UserCircle} title="This person isn’t here" message="Nobody in your library goes by this link any more."><a class="btn sm" href="/">Go home</a></State>
  {:else}
    <header class="who fade-up">
      <Face person={face} size={132} />
      <div class="about">
        <p class="eyebrow">{details?.knownFor ?? "Person"}</p>
        <h1>{name}</h1>
        {#if life.length > (details?.knownFor ? 1 : 0)}<p class="life">{life.slice(details?.knownFor ? 1 : 0).join(" · ")}</p>{/if}
        {#if about.biography}<button class="bio" onclick={() => (expanded = !expanded)} aria-expanded={expanded}><span class:clamp-3={!expanded}>{about.biography}</span></button>{/if}
      </div>
    </header>

    {#if person}
      <div class="section-head bar">
        <h2>Filmography <span class="faint">· {held} of {filmography.length} in your library</span></h2>
        {#if held && held < filmography.length}<Segmented bind:value={show} size="sm" label="Show" items={[{ value: "all", label: "All" }, { value: "here", label: "In your library" }, { value: "away", label: "Not in your library" }]} />{/if}
      </div>
      <div class="poster-grid stagger">
        {#each shown as item, index (itemKey(item))}<div style:--i={index % 30}><DiscoverCard {item} key="person:{itemKey(item)}" meta={[item.year, item.credit].filter(Boolean).join(" · ") || null} /></div>{/each}
      </div>
      {#if provider && credits.byProvider[provider]}<Attributions attributions={[credits.byProvider[provider]]} />{/if}
    {:else if libraryWorks.length}
      <div class="section-head bar"><h2>In your library</h2></div>
      <div class="poster-grid stagger">
        {#each libraryWorks as work, index (work.id)}<div style:--i={index % 30}><WorkCard {work} key="person:{work.id}" /></div>{/each}
      </div>
    {:else}
      <State compact icon={UserCircle} title="Nothing of theirs is here" message="Titles they’re credited on show up here once they’re in your library." />
    {/if}
  {/if}
</div>

<style>
  .who { display: flex; align-items: flex-start; gap: clamp(18px, 3vw, 36px); margin: 12px 0 40px; }
  .face-skel { width: 132px; height: 132px; border-radius: 50%; flex: none; }
  .lines { display: grid; gap: 12px; flex: 1; padding-top: 18px; }
  .l1 { height: 38px; width: min(360px, 70%); border-radius: 8px; }
  .l2 { height: 14px; width: min(280px, 50%); border-radius: 6px; }
  .about { display: grid; gap: 8px; min-width: 0; max-width: 760px; }
  h1 { font-size: clamp(2rem, 4vw, 3.2rem); font-weight: 750; letter-spacing: -0.04em; line-height: 1.05; }
  .life { color: var(--text-2); font-size: 0.92rem; }
  .bio { text-align: left; color: var(--text-2); line-height: 1.6; cursor: pointer; border-radius: 8px; white-space: pre-line; }
  .bio:hover { color: var(--text); }
  .bar { flex-wrap: wrap; align-items: center; margin-bottom: 18px; }
  .bar h2 span { font-weight: 500; font-size: 0.92rem; }
  @media (max-width: 560px) { .who { flex-direction: column; } .who :global(.face) { width: 96px !important; height: 96px !important; } }
</style>
