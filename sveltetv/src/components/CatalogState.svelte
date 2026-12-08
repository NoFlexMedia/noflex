<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { getContext, tick } from "svelte";
  import { View } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import Button from "./Button.svelte";
  import Icon from "./Icon.svelte";
  import { CATALOG_SCENE, type CatalogScene } from "./catalogScene.js";
  import { color, PAGE_WIDTH, radius, SCREEN, type, weight } from "$theme";

  let { title, detail, icon, error = false, action, actionLabel = "Try again", busy = false, y = SCREEN.height / 2 - 220 }: {
    title: string; detail?: string; icon?: string; error?: boolean; action?: () => void; actionLabel?: string; busy?: boolean; y?: number;
  } = $props();
  const WIDTH = 900;
  const BUTTON = 280;
  const location = useLocation();
  const scene = getContext<CatalogScene | undefined>(CATALOG_SCENE);

  $effect(() => {
    if (action) return;
    const key = location().key;
    let active = true;
    void tick().then(() => { if (active) scene?.focusNav(key); });
    return () => { active = false; };
  });
</script>

<View x={(PAGE_WIDTH - WIDTH) / 2} {y} width={WIDTH} height={440} skipFocus={!action} forwardFocus={0}>
  {#if action}
    <View x={(WIDTH - BUTTON) / 2} y={340} width={BUTTON} height={64} forwardFocus={0}>
      <Button label={busy ? "Working…" : actionLabel} onPress={action} primary disabled={busy} width={BUTTON} />
    </View>
  {/if}
  <View x={WIDTH / 2 - 56} width={112} height={112} borderRadius={radius.xl} color={error ? color.dangerSoft : color.surface2} skipFocus>
    <Icon name={icon ?? (error ? "warning-circle" : "sparkle")} size={56} x={28} y={28} color={error ? color.danger : color.text2} />
  </View>
  <text y={140} width={WIDTH} contain="width" textAlign="center" fontSize={type.title} fontWeight={weight.semibold} skipFocus>{title}</text>
  {#if detail}
    <text y={204} width={WIDTH} contain="width" textAlign="center" maxLines={3} lineHeight={42}
      fontSize={type.body} color={color.text2} skipFocus>{detail}</text>
  {/if}
</View>
