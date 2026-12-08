<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import { getRenderer } from "svelte-tv-native";
  import { createSpriteMap } from "svelte-tv-native/primitives";
  import { bundledImage } from "$lib/bundledImage.js";
  import { ICON_CELL, ICON_CELLS } from "$lib/icons.generated.js";

  /** @type {ReturnType<typeof getRenderer> | undefined} */
  let owner;
  /** @type {ReturnType<typeof createSpriteMap> | undefined} */
  let sprites;

  /** @param {string} name */
  function textureFor(name) {
    const renderer = getRenderer();
    if (!renderer) return undefined;
    if (renderer !== owner || !sprites) {
      owner = renderer;
      sprites = createSpriteMap(bundledImage("icons.png"), Object.entries(ICON_CELLS).map(([name, [x, y]]) => ({
        name, x, y, width: ICON_CELL, height: ICON_CELL,
      })));
    }
    return sprites[name];
  }
</script>

<script>
  import { View } from "svelte-tv-native";
  import { color as palette } from "$theme";

  /** @type {{name: string, size?: number, color?: number, x?: number, y?: number}} */
  let { name, size = 36, color = palette.text, x = 0, y = 0 } = $props();
  const texture = $derived(textureFor(name));
</script>

{#if texture}
  <View {texture} {x} {y} width={size} height={size} {color} skipFocus />
{/if}
