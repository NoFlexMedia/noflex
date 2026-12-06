<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import { untrack } from "svelte";
  import { PhotoSearchStore } from "$houdini";
  import { failure, refetch, request } from "$lib/graphql.js";
  import { ListTimeline } from "$lib/photos/list.svelte.js";
  import { attempt, palette } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import AnalysisNote from "$components/photos/AnalysisNote.svelte";
  import ScopeView from "$components/photos/ScopeView.svelte";
  import PhotosHeader from "$components/photos/PhotosHeader.svelte";

  let { data } = $props();
  let store = $derived(data.results);
  let result = $derived(store ? $store : null);
  let hits = $derived(result?.data?.photoSearch ?? []);
  let error = $derived(failure(result));
  // A search answers its best matches only, 200 at most; more is the same search asked for more.
  const MOST = 200;
  const PAGE = 100;
  const SEARCHED = ["SEMANTIC", "TEXT", "LABELS", "PLACES"];

  // The matches drawn as the timeline draws photos, by when they were taken, as
  // Google Photos shows a search; a new list for each search.
  let timeline = $state(null);
  $effect(() => {
    const query = data.query;
    const next = new ListTimeline(async (offset, first) => {
      const found = await request(new PhotoSearchStore(), { query, first: Math.min(MOST, offset + first) });
      return found.photoSearch.slice(offset).map((hit) => hit.asset);
    }, PAGE);
    untrack(() => (timeline = next));
    return () => next.dispose();
  });
  $effect(() => {
    if (!result?.data || !timeline) return;
    const list = timeline;
    const asked = result.variables?.first ?? PAGE;
    const found = hits.map((hit) => hit.asset);
    untrack(() => list.seed(found, hits.length >= asked && asked < MOST));
  });
  let shown = $derived(timeline?.assets.length ?? 0);
  let summary = $derived(shown ? `${shown < MOST && !timeline?.more ? "" : "The best "}${shown} ${shown === 1 ? "photo" : "photos"}` : null);
</script>

<svelte:head><title>{data.query ? `${data.query} · ` : ""}Photos · NoFlex</title></svelte:head>

<div class="page">
  <PhotosHeader back title={data.query ? `“${data.query}”` : "Search"} subtitle={summary} />
  {#if !data.query}
    <State icon={MagnifyingGlass} title="Search your photos" message="Describe what’s in them, in any language — “dog on a beach”, “birthday cake” — or name a place, a person or pet you’ve named, the text in a photo, a month, or a camera." action={() => (palette.open = true)} actionLabel="Search" />
  {:else if error && !result?.data}
    <State kind="error" title="Search didn’t work" message={error} action={() => refetch(store)} />
  {:else if !result?.data}
    <div class="skeleton results" aria-busy="true"></div>
  {:else if !hits.length}
    <State icon={MagnifyingGlass} title="Nothing matches" message={`No photos match “${data.query}”. Photos are searchable once the server has read them, a little after they’re uploaded.`} />
    <div class="note"><AnalysisNote kinds={SEARCHED} /></div>
  {:else}
    <AnalysisNote kinds={SEARCHED} />
    {#if timeline}{#key timeline}<ScopeView {timeline} kind="search" />{/key}{/if}
    {#if timeline?.more}
      <div class="more"><button class="btn" type="button" onclick={() => attempt(() => timeline.loadMore())} disabled={timeline.loadingMore}>{#if timeline.loadingMore}<span class="spinner sm"></span>{/if}Show more</button></div>
    {:else if shown >= MOST}
      <div class="more"><p>Only the {MOST} closest matches are shown. Add a word, a place or a year to narrow the search.</p></div>
    {/if}
  {/if}
</div>

<style>
  .note { display: flex; justify-content: center; }
  .more { display: flex; justify-content: center; margin-top: 20px; color: var(--text-3); font-size: 0.88rem; text-align: center; }
  .skeleton.results { height: 50vh; border-radius: 12px; }
</style>
