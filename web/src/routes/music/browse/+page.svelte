<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Compass from "phosphor-svelte/lib/Compass";
  import { failure, refetch } from "$lib/graphql.js";
  import { BROWSE_FACETS, browseValues } from "$music/browse";
  import State from "$components/State.svelte";
  import Chip from "$components/ui/Chip.svelte";

  /** Browse (DESIGN.md Music): the genres, moods, styles, decades and labels albums carry, each opening its albums. */
  let { data: route } = $props();
  let store = $derived(route.choices);
  let facets = $derived($store.data?.workFacets ?? []);
  let sections = $derived(BROWSE_FACETS.map((facet) => ({ ...facet, values: browseValues(facets, facet.key) })).filter((section) => section.values.length));
</script>

<svelte:head><title>Browse · Music · NoFlex</title></svelte:head>

{#if failure($store) && !$store.data}
  <State kind="error" title="Browse didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if !$store.data}
  <div class="sections" aria-busy="true">{#each Array(3) as _, index (index)}<div class="skeleton-row"><div class="skeleton heading"></div><div class="skeleton chips"></div></div>{/each}</div>
{:else if !sections.length}
  <State icon={Compass} title="Nothing to browse yet" message="Genres, moods, decades and labels show here once albums carry them." />
{:else}
  <div class="sections">
    {#each sections as section (section.key)}
      <section aria-labelledby="browse-{section.key}">
        <h2 id="browse-{section.key}">{section.title}</h2>
        <div class="chips">
          {#each section.values as value (value.value)}
            <Chip label={value.label} detail={String(value.count)} size="regular" look="outline" href="/music/browse/{section.key}/{encodeURIComponent(value.value)}" title="{value.count} {value.count === 1 ? 'album' : 'albums'}" />
          {/each}
        </div>
      </section>
    {/each}
  </div>
{/if}

<style>
  .sections { display: grid; gap: 30px; }
  h2 { font-size: 1.16rem; margin-bottom: 12px; }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; }
  .heading { width: 140px; height: 22px; border-radius: 8px; margin-bottom: 12px; }
  .skeleton.chips { width: min(640px, 100%); height: 36px; border-radius: 99px; }
</style>
