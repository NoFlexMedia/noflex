<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { View } from "svelte-tv-native";
  import { ambientColor, sized } from "$lib/images.js";
  import { AMBIENT, duration, ease, gradient, richMotion, SCREEN, toward } from "$theme";

  /** @type {{src?: string | null, dim?: boolean, paused?: boolean}} */
  let { src, dim = false, paused = false } = $props();
  const { width, height } = SCREEN;
  const wanted = $derived(src ? sized(src, width, height) : undefined);
  let layers = $state.raw(/** @type {string[]} */ ([]));
  let shown = $state.raw(/** @type {string | undefined} */ (undefined));
  let tint = $state(AMBIENT);
  const ready = new Set();
  const fade = { alpha: { duration: duration.slow * 1.5, easing: ease.inOut } };
  const tintFade = { color: { duration: duration.slow * 1.5, easing: ease.inOut } };
  const cover = /** @type {const} */ ({ resizeMode: { type: "cover" } });
  // The page's dark is the art's own colour, deep enough for text: what's
  // left of the picture fades into it rather than into a neutral black.
  const SHADE = 0.26;
  const shade = $derived.by(() => {
    const channel = (/** @type {number} */ shift) => Math.round(((tint >>> shift) & 0xff) * SHADE) << shift;
    return (channel(24) | channel(16) | channel(8)) >>> 0;
  });
  const alpha = (/** @type {number} */ rgb, /** @type {number} */ a) => (rgb | a) >>> 0;
  const left = $derived(gradient([alpha(shade, 0xfa), alpha(shade, 0xd9), alpha(shade, 0x73), alpha(shade, 0)], toward.right, [0, 0.35, 0.62, 0.9]));
  const foot = $derived(gradient([alpha(shade, 0xff), alpha(shade, 0xcc), alpha(shade, 0)], toward.up, [0, 0.28, 0.62]));
  // Behind the corner's clock and the page's heading.
  const top = $derived(gradient([alpha(shade, 0xc0), alpha(shade, 0x60), alpha(shade, 0)], toward.down, [0, 0.45, 1]));
  const ambient = $derived(gradient([((tint & 0xffffff00) | 0x33) >>> 0, (tint & 0xffffff00) >>> 0], toward.down));

  $effect(() => {
    if (paused) return;
    const next = wanted;
    untrack(() => {
      // Keep the old texture visible until its replacement is ready to draw.
      if (!next) { shown = undefined; return; }
      if (next === shown) return;
      layers = shown ? [shown, next] : [next];
      for (const layer of ready) if (!layers.includes(layer)) ready.delete(layer);
      if (ready.has(next)) shown = next;
    });
  });

  $effect(() => {
    if (paused) return;
    const url = src;
    let current = true;
    if (url) void ambientColor(url).then((sample) => { if (current) tint = sample ?? AMBIENT; });
    else tint = AMBIENT;
    return () => { current = false; };
  });
</script>

<View {width} {height} skipFocus>
  <View {width} {height} color={alpha(shade, 0xff)} transition={richMotion() ? tintFade : undefined} />
  <View {width} height={height / 1.6} linearGradient={ambient} />
  {#each layers as layer (layer)}
    <View {width} {height} src={layer} textureOptions={cover} transition={richMotion() ? fade : undefined}
      alpha={shown === layer ? 1 : 0.001}
      onEvent={{ loaded: () => { ready.add(layer); if (wanted === layer) shown = layer; }, failed: () => { if (wanted === layer) shown = undefined; } }} />
  {/each}
  <!-- Title sections scroll across the full image and need more contrast than the catalog. -->
  <View {width} {height} color={0x07080b99} alpha={dim ? 1 : 0} transition={richMotion() ? fade : undefined} />
  <View {width} height={260} linearGradient={top} />
  <View {width} {height} linearGradient={left} />
  <View {width} {height} linearGradient={foot} />
</View>
