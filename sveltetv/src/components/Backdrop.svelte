<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { View } from "svelte-tv-native";
  import { BakedGradient } from "svelte-tv-native/primitives";
  import { ambientColor, sized } from "$lib/images.js";
  import { AMBIENT, duration, ease, gradient, richMotion, SCREEN, toward } from "$theme";

  /** @type {{src?: string | null, dim?: boolean, paused?: boolean}} */
  let { src, dim = false, paused = false } = $props();
  const { width, height } = SCREEN;
  const wanted = $derived(src ? sized(src, width, height) : undefined);
  let layers = $state.raw(/** @type {string[]} */ ([]));
  let shown = $state.raw(/** @type {string | undefined} */ (undefined));
  let tint = $state(AMBIENT);
  // The shown image once its fade has ended: it covers the whole screen, so nothing
  // under it is drawn. A TV GPU pays for every layer of every frame.
  let settled = $state.raw(/** @type {string | undefined} */ (undefined));
  const covered = $derived(!!shown && settled === shown);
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
  // The scrims are white, shaded by their views' colour: a baked gradient tinted
  // that way is baked once, not again for every title's shade.
  const WHITE = 0xffffff00;
  const shading = $derived(alpha(shade, 0xff));
  const left = gradient([alpha(WHITE, 0xfa), alpha(WHITE, 0xd9), alpha(WHITE, 0x73), alpha(WHITE, 0)], toward.right, [0, 0.35, 0.62, 0.9]);
  const foot = gradient([alpha(WHITE, 0xff), alpha(WHITE, 0xcc), alpha(WHITE, 0)], toward.up, [0, 0.28, 0.62]);
  // Behind the corner's clock and the page's heading.
  const top = gradient([alpha(WHITE, 0xc0), alpha(WHITE, 0x60), alpha(WHITE, 0)], toward.down, [0, 0.45, 1]);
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
    const current = shown;
    if (!current) { settled = undefined; return; }
    const settle = () => untrack(() => {
      settled = current;
      // The faded-out image, still drawn at a sliver of alpha. Its next node loads afresh.
      layers = layers.filter((layer) => layer === current || layer === wanted);
      for (const layer of ready) if (!layers.includes(layer)) ready.delete(layer);
    });
    if (!richMotion()) { settle(); return; }
    const timer = setTimeout(settle, fade.alpha.duration);
    return () => clearTimeout(timer);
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
  <!-- Hidden rather than unmounted: the backdrop changes with focus, and mounting
       the ambient's tiles again held every key press that changed it. -->
  <View {width} {height} color={alpha(shade, 0xff)} transition={richMotion() ? tintFade : undefined} alpha={covered ? 0 : 1} />
  <BakedGradient {width} height={height / 1.6} linearGradient={ambient} alpha={covered ? 0 : 1} />
  {#each layers as layer (layer)}
    <View {width} {height} src={layer} textureOptions={cover} transition={richMotion() ? fade : undefined}
      alpha={shown === layer ? 1 : 0.001}
      onEvent={{ loaded: () => { ready.add(layer); if (wanted === layer) shown = layer; }, failed: () => { if (wanted === layer) shown = undefined; } }} />
  {/each}
  <!-- Title sections scroll across the full image and need more contrast than the catalog. -->
  <View {width} {height} color={0x07080b99} alpha={dim ? 1 : 0} transition={richMotion() ? fade : undefined} />
  <BakedGradient {width} height={260} linearGradient={top} color={shading} />
  <BakedGradient {width} {height} linearGradient={left} color={shading} />
  <BakedGradient {width} {height} linearGradient={foot} color={shading} />
</View>
