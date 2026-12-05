<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import Tile from "./Tile.svelte";

  /**
   * Photos as an even grid of squares, for lists that aren't a timeline:
   * search results, a person's or a place's photos. `assets` are
   * `PhotoTile`s; `onopen(asset)` opens one, or with `selected` (a Set of
   * work ids) set, a press toggles it instead through `ontoggle`.
   */
  let { assets, onopen, selected = null, ontoggle = null, label = (asset) => "Photo" } = $props();
</script>

<ul class="grid">
  {#each assets as asset (asset.workId)}
    <li class:chosen={selected?.has(asset.workId)}>
      <Tile {asset} label={label(asset)} onopen={selected ? () => ontoggle(asset) : onopen} />
      {#if selected}
        <span class="check" aria-hidden="true">{#if selected.has(asset.workId)}<Check size={14} weight="bold" />{/if}</span>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 4px; padding: 0; margin: 0; list-style: none; }
  li { position: relative; aspect-ratio: 1; }
  li.chosen :global(.tile) { outline: 3px solid var(--accent); outline-offset: -3px; }
  /* Top left, where a timeline's pick is: the tile's own badge (video, burst, GIF) is top right. */
  .check { position: absolute; top: 8px; left: 8px; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 50%; border: 2px solid #fff; background: rgb(0 0 0 / 0.3); color: var(--accent-ink, #000); pointer-events: none; }
  li.chosen .check { background: var(--accent); border-color: var(--accent); }
  @media (max-width: 640px) { .grid { grid-template-columns: repeat(auto-fill, minmax(104px, 1fr)); gap: 2px; } }
</style>
