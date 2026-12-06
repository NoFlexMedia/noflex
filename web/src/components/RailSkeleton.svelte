<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A rail's shape while it loads: its heading, then poster cards at a rail's size, so
     nothing jumps when the real one takes its place. -->
<script>
  let { cards = 7 } = $props();
</script>

<div class="rail-skeleton" aria-hidden="true">
  <div class="skeleton title"></div>
  <div class="cards">{#each Array(cards) as _}<div class="skeleton card"></div>{/each}</div>
</div>

<style>
  .title { width: 200px; height: 22px; border-radius: 8px; margin-bottom: 16px; }
  .cards { display: grid; grid-auto-flow: column; grid-auto-columns: clamp(132px, 14vw, 184px); gap: 16px; overflow: hidden; }
  .card { aspect-ratio: 2 / 3; }
</style>
