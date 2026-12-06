<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Poster cards' shape while they load: the 2:3 artwork and the caption's two lines
     beneath it, at whatever width the grid or row around them gives a card, so the
     real cards land where these stood. -->
<script>
  let { count = 1 } = $props();
</script>

{#each Array(count) as _}
  <div class="poster-skeleton" aria-hidden="true"><div class="skeleton art"></div><div class="skeleton line"></div><div class="skeleton line short"></div></div>
{/each}

<style>
  .poster-skeleton { display: grid; align-content: start; min-width: 0; }
  /* Bars centred on WorkCard's caption lines: title, then year and kind. */
  .art { aspect-ratio: 2 / 3; margin-bottom: 13px; }
  .line { height: 12px; width: 78%; margin: 0 2px; border-radius: 5px; }
  .short { width: 46%; margin: 8px 2px 3px; }
</style>
