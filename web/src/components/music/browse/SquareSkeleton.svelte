<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Music's cards while they load: square art (a circle for artists) and the
     caption's two lines, at whatever width the grid or rail gives a card. -->
<script>
  let { count = 1, round = false } = $props();
</script>

{#each Array(count) as _}
  <div class="square-skeleton" class:round aria-hidden="true"><div class="skeleton art"></div><div class="skeleton line"></div><div class="skeleton line short"></div></div>
{/each}

<style>
  .square-skeleton { display: grid; align-content: start; min-width: 0; }
  .art { aspect-ratio: 1; margin-bottom: 13px; }
  .round .art { border-radius: 50%; }
  .line { height: 12px; width: 78%; margin: 0 2px; border-radius: 5px; }
  .round .line { justify-self: center; }
  .short { width: 46%; margin: 8px 2px 3px; }
</style>
