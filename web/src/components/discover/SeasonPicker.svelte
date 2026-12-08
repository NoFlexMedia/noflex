<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * Which seasons of a series a request asks for: `all` for the whole
   * series, otherwise `selected`, and `future` for seasons still to come.
   * `seasons` are the catalogue's, with how much of each the library holds.
   * A viewer can't ask for what the library has whole (`lockHeld`); an
   * administrator can, as a 4K request still wants it.
   */
  let { seasons = [], all = $bindable(true), selected = $bindable([]), future = $bindable(true), lockHeld = true, loading = false } = $props();

  let shown = $derived(seasons.filter((season) => season.number > 0 || season.availability !== "FULL"));
  const held = (season) => lockHeld && season.availability === "FULL";
  let wanted = $derived(shown.filter((season) => !held(season)));
  let picked = $derived(all ? wanted.map((season) => season.number) : selected);

  function toggle(number) {
    const base = all ? wanted.map((season) => season.number) : selected;
    all = false;
    selected = base.includes(number) ? base.filter((n) => n !== number) : [...base, number].sort((a, b) => a - b);
  }

  function note(season) {
    if (season.availability === "PARTIAL") return `${season.episodesInLibrary} of ${season.airedEpisodeCount ?? season.episodeCount} in your library`;
    if (season.availability === "FULL") return "In your library";
    return season.episodeCount == null ? "" : `${season.episodeCount} ${season.episodeCount === 1 ? "episode" : "episodes"}`;
  }
</script>

<fieldset class="seasons">
  <legend>Seasons</legend>
  <label class="check all"><input type="checkbox" checked={all} onchange={(event) => { all = event.currentTarget.checked; if (all) selected = []; }} /><span>All seasons{#if lockHeld && wanted.length && wanted.length < shown.length}<small> · the {wanted.length} not in your library</small>{/if}</span></label>
  <ul>
    {#if loading}
      {#each Array(3) as _}<li><span class="skeleton row"></span></li>{/each}
    {:else}
      {#each shown as season, index (`${season.number}:${index}`)}
        <li>
          <label class="check" class:have={held(season)}>
            <input type="checkbox" disabled={held(season)} checked={held(season) || picked.includes(season.number)} onchange={() => toggle(season.number)} />
            <span>{season.title || (season.number ? `Season ${season.number}` : "Specials")}<small>{note(season)}</small></span>
          </label>
        </li>
      {:else}
        <li class="faint">No seasons are listed yet.</li>
      {/each}
    {/if}
  </ul>
  <label class="toggle"><input type="checkbox" class="switch" bind:checked={future} /><span><strong>Future seasons</strong><small>Keep watching for seasons still to come.</small></span></label>
</fieldset>

<style>
  .seasons { display: grid; gap: 10px; margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 8px; font-size: 0.84rem; font-weight: 550; color: var(--text-2); }
  .seasons ul { display: grid; gap: 2px; max-height: 240px; overflow-y: auto; padding: 4px 0 4px 28px; }
  .seasons .check { width: 100%; padding: 5px 0; }
  .check span { display: flex; align-items: baseline; gap: 10px; flex-wrap: wrap; }
  .check small { color: var(--text-3); font-size: 0.8rem; }
  .check.have { opacity: 0.6; cursor: default; }
  .all { font-weight: 600; color: var(--text); }
  .skeleton.row { display: block; height: 22px; border-radius: 6px; }
</style>
