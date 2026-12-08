<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { Text, View } from "svelte-tv-native";
  import { bundledImage } from "$lib/bundledImage.js";
  import { color, weight } from "../theme.js";

  /** @type {{size?: number, wordmark?: boolean}} */
  let { size = 56, wordmark = false } = $props();
</script>

<View width={wordmark ? 3.1 * size : size} height={size} skipFocus>
  <View width={size} height={size} src={bundledImage("brand.png")} />
  {#if wordmark}
    <Text x={size + size * 0.28} height={size} lineHeight={size} fontSize={size * 0.57} fontWeight={weight.bold} color={color.text}>NoFlex</Text>
  {/if}
</View>
