<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { Text, View } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import { color, PAGE_WIDTH, type, weight } from "../theme.js";

  /** @type {{title: string, detail?: string, action?: () => void, actionLabel?: string, busy?: boolean}} */
  let { title, detail, action, actionLabel = "Try again", busy = false } = $props();
  const WIDTH = 900;
  const BUTTON = 280;
  const top = $derived(detail ? 244 : 120);
  const actionable = $derived(!!action && !busy);
</script>

<View width={PAGE_WIDTH} height={top + (action ? 82 : 0)} skipFocus={!actionable} forwardFocus={0}>
  {#if action}
    <View x={(PAGE_WIDTH - BUTTON) / 2} y={top} width={BUTTON} height={64} forwardFocus={0} skipFocus={busy}>
      <Button label={busy ? 'Working…' : actionLabel} onPress={() => action?.()} primary disabled={busy} width={BUTTON} />
    </View>
  {/if}
  <Text x={(PAGE_WIDTH - WIDTH) / 2} y={16} width={WIDTH} contain="width" textAlign="center"
    maxLines={2} lineHeight={48} fontSize={type.title} fontWeight={weight.semibold} color={color.text}>
    {title}
  </Text>
  {#if detail}
    <Text x={(PAGE_WIDTH - WIDTH) / 2} y={114} width={WIDTH} contain="width" textAlign="center"
      maxLines={3} lineHeight={38} fontSize={type.body} color={color.text2}>
      {detail}
    </Text>
  {/if}
</View>
