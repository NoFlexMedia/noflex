<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import { getRenderer } from "svelte-tv-native";
  import { createSpriteMap } from "svelte-tv-native/primitives";
  import { bundledImage, bundledTiers } from "$lib/bundledImage.js";
  import { ICON_CELLS, ICON_GUTTER, ICON_TIERS } from "$lib/icons.generated.js";
  import { iconTier } from "$lib/sprites.js";

  const tiers = bundledTiers("icons", ICON_TIERS);
  /** @type {ReturnType<typeof getRenderer> | undefined} */
  let owner;
  /** @type {Map<number, ReturnType<typeof createSpriteMap>>} */
  const sheets = new Map();

  /** @param {string} name @param {number} size */
  function textureFor(name, size) {
    const renderer = getRenderer();
    if (!renderer) return undefined;
    if (renderer !== owner) { owner = renderer; sheets.clear(); }
    const tier = iconTier(size, tiers);
    let sprites = sheets.get(tier);
    if (!sprites) {
      const stride = tier + ICON_GUTTER;
      sprites = createSpriteMap(bundledImage(`icons-${tier}.png`), Object.entries(ICON_CELLS).map(([name, [column, row]]) => ({
        name, x: column * stride, y: row * stride, width: tier, height: tier,
      })));
      sheets.set(tier, sprites);
    }
    return sprites[name];
  }
</script>

<script>
  import { View } from "svelte-tv-native";
  import { color as palette } from "$theme";

  /** @type {{name: string, size?: number, color?: number, x?: number, y?: number}} */
  let { name, size = 36, color = palette.text, x = 0, y = 0 } = $props();
  const texture = $derived(textureFor(name, size));
</script>

{#if texture}
  <View {texture} {x} {y} width={size} height={size} {color} skipFocus />
{/if}
