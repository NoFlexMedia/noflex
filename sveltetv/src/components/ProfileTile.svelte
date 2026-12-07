<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "$components/Icon.svelte";
  import { color, motion, richMotion, type, weight } from "../theme.js";

  let { label, caption = "", locked = false, autofocus = false, onPress, children }: {
    label: string; caption?: string; locked?: boolean; autofocus?: boolean; onPress: () => void; children: Snippet;
  } = $props();
  let focused = $state(false);
  const transition = { scale: motion.spring };
</script>

<view width={260} height={330} scale={focused ? 1.08 : 1} transition={richMotion() ? transition : undefined} {autofocus} announce={label} onFocusChanged={(has: boolean) => { focused = has; }} onEnter={(event: KeyboardEvent) => { if (!event?.repeat) onPress(); return true; }}>
  <view x={22} y={12} width={216} height={216} borderRadius={108} color={color.light} alpha={focused ? 1 : 0} />
  <view x={30} y={20} width={200} height={200} borderRadius={100} color={color.bg}>
    {@render children()}
  </view>
  {#if locked}
    <view x={174} y={164} width={60} height={60} borderRadius={30} color={color.bgRaised} border={{ width: 2, color: color.lineStrong }}>
      <Icon name="lock-key" size={32} x={14} y={14} />
    </view>
  {/if}
  <text y={246} width={260} contain="width" maxLines={1} textAlign="center" fontSize={type.body} fontWeight={weight.semibold} color={focused ? color.text : color.text2}>{label}</text>
  <text y={290} width={260} contain="width" maxLines={1} textAlign="center" fontSize={22} color={color.text3}>{caption}</text>
</view>
