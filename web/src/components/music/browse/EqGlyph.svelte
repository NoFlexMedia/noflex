<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The playing track's mark in place of its number: three bars that bounce while
     it plays and rest while it's paused, still under reduced motion. -->
<script>
  let { playing = true } = $props();
</script>

<span class="eq" class:playing role="img" aria-label={playing ? "Playing" : "Paused"}><i></i><i></i><i></i></span>

<style>
  .eq { display: inline-flex; align-items: flex-end; gap: 2px; width: 14px; height: 14px; color: var(--accent); }
  i { flex: 1; height: 35%; border-radius: 1px; background: currentColor; transform-origin: bottom; }
  i:nth-child(2) { height: 70%; }
  i:nth-child(3) { height: 50%; }
  .playing i { animation: bounce 900ms var(--ease-in-out) infinite alternate; }
  .playing i:nth-child(2) { animation-duration: 700ms; animation-delay: -300ms; }
  .playing i:nth-child(3) { animation-duration: 1100ms; animation-delay: -600ms; }
  @keyframes bounce { from { transform: scaleY(0.3); } to { transform: scaleY(1.35); } }
  @media (prefers-reduced-motion: reduce) { .playing i { animation: none; } }
</style>
