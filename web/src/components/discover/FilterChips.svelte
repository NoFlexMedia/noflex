<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { fade } from "svelte/transition";
  import { choiceOf, emptyFilter, languageName, LISTS } from "$lib/discoverFilter.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";

  /** What narrows a filtered grid, each a chip that removes itself, then Clear all. */
  let { filter, onchange } = $props();

  const dateFormat = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
  const when = (iso) => dateFormat.format(new Date(`${iso}T00:00:00`));

  let chips = $derived.by(() => {
    const out = [];
    for (const list of LISTS) {
      if (list.key === "networks" && filter.kind === "MOVIE") continue;
      for (const id of filter[list.key]) {
        const name = choiceOf(filter.kind, list.facet, id)?.name;
        out.push({ key: `${list.key}:${id}`, label: list.key === "keywords" && name ? `“${name}”` : (name ?? "…"), remove: { [list.key]: filter[list.key].filter((other) => other !== id) } });
      }
    }
    if (filter.from || filter.to) {
      const label = filter.from && filter.to ? `${when(filter.from)} – ${when(filter.to)}` : filter.from ? `From ${when(filter.from)}` : `Until ${when(filter.to)}`;
      out.push({ key: "dates", label, remove: { from: null, to: null } });
    }
    if (filter.minRating) out.push({ key: "rating", label: `Rated ${filter.minRating}+`, remove: { minRating: null } });
    if (filter.minVotes) out.push({ key: "votes", label: `${filter.minVotes.toLocaleString()}+ votes`, remove: { minVotes: null } });
    if (filter.minRuntime || filter.maxRuntime != null) {
      const label = filter.minRuntime && filter.maxRuntime != null ? `${filter.minRuntime}–${filter.maxRuntime} min` : filter.minRuntime ? `${filter.minRuntime} min or longer` : `Up to ${filter.maxRuntime} min`;
      out.push({ key: "runtime", label, remove: { minRuntime: null, maxRuntime: null } });
    }
    if (filter.language) out.push({ key: "language", label: choiceOf(filter.kind, "LANGUAGE", filter.language)?.name ?? languageName(filter.language), remove: { language: null } });
    return out;
  });
</script>

{#if chips.length}
  <div class="chips" aria-label="Filters in use">
    {#each chips as chip (chip.key)}
      <span class="slot" transition:fade={{ duration: motionMs(160) }}><Chip label={chip.label} size="regular" selected onremove={() => onchange({ ...filter, ...chip.remove })} /></span>
    {/each}
    {#if chips.length > 1}
      <button class="btn ghost sm" onclick={() => onchange({ ...emptyFilter(filter.kind), sort: filter.sort, ascending: filter.ascending })}>Clear all</button>
    {/if}
  </div>
{/if}

<style>
  .chips { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin: -6px 0 22px; }
  .slot { display: flex; min-width: 0; max-width: 100%; }
</style>
