<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ClockCounterClockwise from "phosphor-svelte/lib/ClockCounterClockwise";
  import Radio from "phosphor-svelte/lib/Radio";
  import Shovel from "phosphor-svelte/lib/Shovel";
  import VinylRecord from "phosphor-svelte/lib/VinylRecord";
  import { MusicRadioChoicesStore } from "$houdini";
  import { fetchQuery } from "$lib/graphql.js";
  import { startRadio } from "$lib/music/player.svelte.js";
  import { radioChoicesFromFacets } from "$music/browse";
  import Chip from "$components/ui/Chip.svelte";

  /**
   * Stations that never end, started from what the library holds: the whole
   * of it, its less-heard tracks by the artists the listener loves, whole
   * albums at random, a genre, mood or style its tracks carry, a decade, or a
   * walk through the years from the oldest. Each starts at once; the server
   * keeps it going.
   */
  const LIBRARY = [
    { kind: "LIBRARY", label: "Library radio", icon: Radio, hint: "What you play and rate most, and what you haven’t heard in a while" },
    { kind: "DEEP_CUTS", label: "Deep cuts", icon: Shovel, hint: "The less-heard tracks of the artists you love" },
    { kind: "RANDOM_ALBUM", label: "Random albums", icon: VinylRecord, hint: "Whole albums picked at random, back to back" },
  ];
  const store = new MusicRadioChoicesStore();
  $effect(() => { fetchQuery(store); });
  let choices = $derived(radioChoicesFromFacets($store.data?.workFacets ?? []));
  const MAX = 12;
  let rows = $derived([
    { title: "Genres", kind: "GENRE", items: choices.genre.slice(0, MAX) },
    { title: "Moods", kind: "MOOD", items: choices.mood.slice(0, MAX) },
    { title: "Styles", kind: "STYLE", items: choices.style.slice(0, MAX) },
    { title: "Decades", kind: "DECADE", items: choices.decades.map((decade) => ({ value: String(decade), label: `${decade}s` })) },
  ].filter((row) => row.items.length));
</script>

<section class="radios" aria-labelledby="radios-title">
  <h2 id="radios-title">Radio</h2>
  <p class="lead">Stations that keep going, from what your library holds.</p>
  <div class="rows">
    <div class="row">
      <span class="label">Your library</span>
      <div class="chips">
        {#each LIBRARY as station (station.kind)}<Chip label={station.label} icon={station.icon} title={station.hint} size="regular" look="outline" onclick={() => startRadio({ kind: station.kind })} />{/each}
      </div>
    </div>
    {#each rows as row (row.kind)}
      <div class="row">
        <span class="label">{row.title}</span>
        <div class="chips">
          {#each row.items as item (item.value)}<Chip label={item.label} size="regular" look="outline" onclick={() => startRadio({ kind: row.kind, value: item.value })} />{/each}
        </div>
      </div>
    {/each}
    {#if choices.earliest}
      <div class="row">
        <span class="label">Time travel</span>
        <div class="chips"><Chip label="Through the years from the {choices.earliest}s" icon={ClockCounterClockwise} size="regular" look="outline" onclick={() => startRadio({ kind: "TIME_TRAVEL", value: String(choices.earliest) })} /></div>
      </div>
    {/if}
  </div>
</section>

<style>
  h2 { font-size: 1.16rem; }
  .lead { color: var(--text-3); font-size: 0.88rem; margin-top: 2px; }
  .rows { display: grid; gap: 12px; margin-top: 14px; }
  .row { display: grid; grid-template-columns: 110px minmax(0, 1fr); align-items: start; gap: 12px; }
  .label { padding-top: 6px; color: var(--text-2); font-size: 0.86rem; font-weight: 600; }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; }
  @media (max-width: 599px) { .row { grid-template-columns: minmax(0, 1fr); gap: 6px; } .label { padding-top: 0; } }
</style>
