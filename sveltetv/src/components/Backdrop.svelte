<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { View } from "svelte-tv-native";
  import { ambientColor, sized } from "$lib/images.js";
  import { AMBIENT, color, duration, ease, gradient, richMotion, SCREEN, toward } from "$theme";

  /** @type {{src?: string | null, dim?: boolean, paused?: boolean}} */
  let { src, dim = false, paused = false } = $props();
  const { width, height } = SCREEN;
  const wanted = $derived(src ? sized(src, width, height) : undefined);
  let layers = $state.raw(/** @type {string[]} */ ([]));
  let shown = $state.raw(/** @type {string | undefined} */ (undefined));
  let tint = $state(AMBIENT);
  const ready = new Set();
  const fade = { alpha: { duration: duration.slow * 1.5, easing: ease.inOut } };
  const cover = /** @type {const} */ ({ resizeMode: { type: "cover" } });
  const left = gradient([0x07080bfa, 0x07080bd9, 0x07080b73, 0x07080b00], toward.right, [0, 0.35, 0.62, 0.9]);
  const foot = gradient([color.bg, 0x07080bcc, 0x07080b00], toward.up, [0, 0.28, 0.62]);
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
  <View {width} {height} color={color.bg} />
  <View {width} height={height / 1.6} linearGradient={ambient} />
  {#each layers as layer (layer)}
    <View {width} {height} src={layer} textureOptions={cover} transition={richMotion() ? fade : undefined}
      alpha={shown === layer ? 1 : 0.001}
      onEvent={{ loaded: () => { ready.add(layer); if (wanted === layer) shown = layer; }, failed: () => { if (wanted === layer) shown = undefined; } }} />
  {/each}
  <!-- Title sections scroll across the full image and need more contrast than the catalog. -->
  <View {width} {height} color={0x07080b99} alpha={dim ? 1 : 0} transition={richMotion() ? fade : undefined} />
  <View {width} {height} linearGradient={left} />
  <View {width} {height} linearGradient={foot} />
</View>
