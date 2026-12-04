<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  // Eight drifting columns of tiles; hues are spread so the wall reads as
  // a shelf of artwork without needing (unauthenticated) image access.
  const columns = Array.from({ length: 8 }, (_, column) =>
    Array.from({ length: 7 }, (_, row) => ({ hue: (column * 47 + row * 83) % 360, tall: (column + row) % 3 === 0 })),
  );
</script>

<div class="wall" aria-hidden="true">
  <div class="plane">
    {#each columns as column, index}
      <div class="column" style:--speed="{48 + (index % 3) * 14}s" style:--dir={index % 2 ? "reverse" : "normal"}>
        {#each [...column, ...column] as tile}
          <span class="tile" class:tall={tile.tall} style:--h={tile.hue}></span>
        {/each}
      </div>
    {/each}
  </div>
</div>
<div class="vignette" aria-hidden="true"></div>

<style>
  .wall { position: absolute; inset: -10%; z-index: -2; perspective: 1400px; overflow: hidden; }
  .plane { position: absolute; inset: -20% -10%; display: flex; gap: 18px; justify-content: center; transform: rotateX(32deg) rotateZ(-14deg) translateZ(-120px); transform-style: preserve-3d; }
  .column { display: flex; flex-direction: column; gap: 18px; width: 170px; flex: none; animation: drift var(--speed) linear infinite; animation-direction: var(--dir); will-change: transform; }
  @keyframes drift { to { transform: translateY(-50%); } }
  .tile { flex: none; height: 240px; border-radius: 16px; background: radial-gradient(120% 70% at 20% 10%, hsl(var(--h) 55% 38%), transparent 65%), radial-gradient(90% 80% at 90% 100%, hsl(calc(var(--h) + 50) 45% 24%), transparent 70%), hsl(var(--h) 30% 12%); box-shadow: 0 30px 60px -30px rgb(0 0 0 / 0.9), inset 0 1px 0 rgb(255 255 255 / 0.08); }
  .tile.tall { height: 300px; }
  .vignette { position: absolute; inset: 0; z-index: -1; background: radial-gradient(80% 90% at 75% 50%, rgb(7 8 11 / 0.55), rgb(7 8 11 / 0.92) 70%), linear-gradient(90deg, rgb(7 8 11 / 0.92) 10%, rgb(7 8 11 / 0.4) 55%, rgb(7 8 11 / 0.75)); }
  @media (prefers-reduced-motion: reduce) { .column { animation: none; } }
</style>
