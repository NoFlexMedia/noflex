<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { music, releaseSpectrum, spectrum } from "$lib/music/engine.svelte.js";
  import { richMotion } from "$theme";

  /**
   * What's playing as a few soft bars on the equalizer's log axis (20 Hz to
   * 20 kHz), behind its curve (DESIGN.md Music). It measures only where the
   * engine can tap the sound cheaply (Web Audio on webOS, Tizen and a browser;
   * not Android's ExoPlayer), only while music plays, and never without rich
   * motion. A TV's GPU is fill-bound, so it's a couple of dozen bars a dozen
   * times a second rather than a filled curve every frame.
   */
  let { width, height, tint }: { width: number; height: number; tint: number } = $props();
  const BARS = 24;
  const FPS_MS = 80;
  const GAP = 6;
  const BAR = $derived((width - GAP * (BARS - 1)) / BARS);
  let levels = $state.raw<number[]>(Array(BARS).fill(0));

  $effect(() => {
    if (!music.playing || !richMotion()) { levels = Array(BARS).fill(0); return; }
    const analyser = spectrum();
    if (!analyser) return;
    const data = new Uint8Array(analyser.frequencyBinCount);
    const nyquist = analyser.context.sampleRate / 2;
    // Each bar takes the loudest bin between its edge and the next, so the treble isn't a few lone bins.
    const edges = Array.from({ length: BARS + 1 }, (_, index) => 20 * 1000 ** (index / BARS));
    const bins = edges.map((frequency) => Math.min(data.length - 1, Math.round((frequency / nyquist) * data.length)));
    const timer = setInterval(() => {
      analyser.getByteFrequencyData(data);
      const next: number[] = [];
      for (let bar = 0; bar < BARS; bar++) {
        let peak = 0;
        for (let bin = bins[bar]!; bin <= Math.max(bins[bar]!, bins[bar + 1]! - 1); bin++) peak = Math.max(peak, data[bin]!);
        next.push(peak / 255);
      }
      levels = next;
    }, FPS_MS);
    return () => { clearInterval(timer); releaseSpectrum(); };
  });
</script>

<view {width} {height} skipFocus>
  {#each levels as level, index (index)}
    <view x={index * (BAR + GAP)} y={height - Math.round(level * height * 0.9)} width={BAR} height={Math.round(level * height * 0.9)} color={tint} />
  {/each}
</view>
