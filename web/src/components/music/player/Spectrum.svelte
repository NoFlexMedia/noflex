<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The live spectrum of what plays here, as a soft filled line on a log
     frequency axis from `min` to `max` Hz (the equalizer's own). It draws only
     while music plays here, it's on screen and the tab is shown, and never
     under reduced motion; otherwise it lets the graph's tap go and fades out. -->
<script>
  import { MediaQuery } from "svelte/reactivity";
  import { music, releaseSpectrum, spectrum } from "$lib/music/player.svelte.js";

  let { min = 20, max = 20_000 } = $props();

  const POINTS = 96;
  const reduced = new MediaQuery("(prefers-reduced-motion: reduce)");
  let canvas = $state();
  let onScreen = $state(false);
  let shown = $state(typeof document === "undefined" || !document.hidden);
  let active = $derived(onScreen && shown && music.playing && !music.remote && !reduced.current);

  $effect(() => {
    if (!canvas) return;
    const observer = new IntersectionObserver(([entry]) => (onScreen = entry.isIntersecting));
    observer.observe(canvas);
    const visibility = () => (shown = !document.hidden);
    document.addEventListener("visibilitychange", visibility);
    return () => { observer.disconnect(); document.removeEventListener("visibilitychange", visibility); };
  });

  $effect(() => {
    if (!active || !canvas) return;
    const analyser = spectrum();
    if (!analyser) return;
    const context = canvas.getContext("2d");
    const data = new Float32Array(analyser.frequencyBinCount);
    const nyquist = analyser.context.sampleRate / 2;
    const accent = getComputedStyle(canvas).getPropertyValue("--accent").trim() || "#d4ff5a";
    // Each point reads the bins between it and the next, so the treble isn't a few lone bins.
    const edges = Array.from({ length: POINTS + 1 }, (_, index) => min * (max / min) ** (index / POINTS));
    const bins = edges.map((frequency) => Math.min(data.length - 1, Math.round((frequency / nyquist) * data.length)));
    const levels = new Float32Array(POINTS);
    let frame = 0;
    const draw = () => {
      frame = requestAnimationFrame(draw);
      const width = canvas.clientWidth * devicePixelRatio;
      const height = canvas.clientHeight * devicePixelRatio;
      if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
      analyser.getFloatFrequencyData(data);
      for (let point = 0; point < POINTS; point++) {
        let peak = -Infinity;
        for (let bin = bins[point]; bin <= Math.max(bins[point], bins[point + 1] - 1); bin++) peak = Math.max(peak, data[bin]);
        levels[point] = Math.min(1, Math.max(0, (peak - analyser.minDecibels) / (analyser.maxDecibels - analyser.minDecibels)));
      }
      context.clearRect(0, 0, width, height);
      context.beginPath();
      context.moveTo(0, height);
      // A smooth line through the points' midpoints.
      let previousX = 0, previousY = height - levels[0] * height;
      context.lineTo(previousX, previousY);
      for (let point = 1; point < POINTS; point++) {
        const x = (point / (POINTS - 1)) * width;
        const y = height - levels[point] * height * 0.92;
        context.quadraticCurveTo(previousX, previousY, (previousX + x) / 2, (previousY + y) / 2);
        previousX = x;
        previousY = y;
      }
      context.lineTo(width, previousY);
      context.lineTo(width, height);
      context.closePath();
      const fill = context.createLinearGradient(0, 0, 0, height);
      fill.addColorStop(0, accent);
      fill.addColorStop(1, "transparent");
      context.globalAlpha = 0.22;
      context.fillStyle = fill;
      context.fill();
      context.globalAlpha = 0.4;
      context.strokeStyle = accent;
      context.lineWidth = devicePixelRatio;
      context.stroke();
      context.globalAlpha = 1;
    };
    draw();
    return () => {
      cancelAnimationFrame(frame);
      releaseSpectrum();
    };
  });
</script>

<canvas class="spectrum" class:active bind:this={canvas} aria-hidden="true"></canvas>

<style>
  .spectrum { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; opacity: 0; transition: opacity 600ms var(--ease-out); }
  .active { opacity: 1; }
</style>
