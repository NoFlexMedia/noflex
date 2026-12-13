<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import Star from "phosphor-svelte/lib/Star";
  import { prefersReducedMotion, reveal } from "$lib/actions";
  import { scene } from "$lib/scenes";

  const GRACE = 30;
  // docs/IMAGE_ENCODING.md, "Optimized photos": the default AVIF copy averages 39% of the original.
  const COPY = 0.39;

  // Prerendered, and with reduced motion, the grace period is over.
  let day = $state(GRACE);
  let timer = 0;
  $effect(() => () => clearInterval(timer));
  function start() {
    if (prefersReducedMotion() || timer) return;
    day = 0;
    let hold = 6;
    timer = setInterval(() => {
      if (hold > 0) { hold--; return; }
      if (day >= GRACE) { day = 0; hold = 6; return; }
      day++;
      if (day === GRACE) hold = 36;
    }, 110);
  }
  const gone = $derived(day >= GRACE);
</script>

<div class="saver panel" use:reveal={start}>
  <div class="files">
    <div class="file" class:gone>
      <span class="thumb" style:background={scene("harbor", 4 / 3)}></span>
      <span class="name"><strong>Original</strong><small>{gone ? `Deleted after ${GRACE} days` : `Kept for ${GRACE} days`}</small></span>
      <span class="bar"><span style:width={gone ? "0%" : "100%"}></span></span>
    </div>
    <div class="file">
      <span class="thumb" style:background={scene("harbor", 4 / 3)}></span>
      <span class="name"><strong>AVIF copy</strong><small>Verified by decoding</small></span>
      <span class="bar copy"><span style:width="{COPY * 100}%"></span></span>
    </div>
  </div>
  <ul class="kept" aria-label="Details preserved in the copy">
    <li><Check size={12} weight="bold" />Date and camera</li>
    <li><Check size={12} weight="bold" />Location</li>
    <li><Check size={12} weight="bold" />Color profile</li>
    <li><Check size={12} weight="bold" />HDR gain map</li>
  </ul>
  <div class="track" role="img" aria-label="Day {day} of a {GRACE}-day grace period">
    <span class="fill" style:width="{(day / GRACE) * 100}%"></span>
    <span class="label start">Uploaded</span>
    <span class="label end" class:on={gone}>Day {GRACE}</span>
  </div>
  <div class="rules">
    <p><Star size={15} weight="fill" /><span>Choose <strong>Full fidelity</strong> for a photo, an album or your whole library to keep the originals.</span></p>
    <p><ShieldCheck size={15} weight="fill" /><span>NoFlex always keeps <strong>RAW files</strong>.</span></p>
  </div>
</div>

<style>
  .saver { display: grid; gap: 18px; padding: 20px; box-shadow: var(--shadow-3); background: linear-gradient(180deg, rgb(255 255 255 / 0.05), rgb(255 255 255 / 0.02)); }
  .files { display: grid; gap: 10px; }
  .file { display: grid; grid-template-columns: 54px minmax(0, 0.8fr) minmax(0, 1.2fr); align-items: center; gap: 12px; transition: opacity 800ms var(--ease-out); }
  .file.gone { opacity: 0.45; }
  .thumb { aspect-ratio: 4 / 3; border-radius: 6px; }
  .name { display: grid; min-width: 0; }
  .name strong { font-size: 0.9rem; }
  .name small { color: var(--text-3); font-size: 0.76rem; }
  .bar { height: 8px; border-radius: 99px; background: rgb(255 255 255 / 0.07); overflow: hidden; }
  .bar span { display: block; height: 100%; border-radius: inherit; background: var(--text-3); transition: width 900ms var(--ease-in-out); }
  .bar.copy span { background: var(--accent); }
  .kept { display: flex; flex-wrap: wrap; gap: 6px; }
  .kept li { display: inline-flex; align-items: center; gap: 5px; height: 24px; padding: 0 9px; border-radius: 999px; background: var(--surface-2); color: var(--text-2); font-size: 0.74rem; font-weight: 550; }
  .kept :global(svg) { color: var(--accent); }
  .track { position: relative; height: 4px; margin: 6px 0 22px; border-radius: 99px; background: rgb(255 255 255 / 0.1); }
  .fill { position: absolute; inset: 0 auto 0 0; border-radius: inherit; background: var(--focus); transition: width 110ms linear; }
  .label { position: absolute; top: 12px; color: var(--text-3); font-size: 0.74rem; font-weight: 550; }
  .start { left: 0; }
  .end { right: 0; transition: color var(--t); }
  .end.on { color: var(--focus); }
  .rules { display: grid; gap: 8px; padding-top: 14px; border-top: 1px solid var(--line); }
  .rules p { display: flex; gap: 9px; color: var(--text-2); font-size: 0.84rem; }
  .rules :global(svg) { flex: none; margin-top: 3px; color: var(--text-3); }
  .rules strong { color: var(--text); font-weight: 600; }
</style>
