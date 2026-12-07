<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  import type { Choice } from "$tracks";

  export type SheetChoice = Choice & { more?: boolean; on?: boolean; id?: string };
</script>

<script lang="ts">
  import { Column, isElementNode, Text, View, type ElementNode, type FocusNode } from "sveltetv";
  import type { Snippet } from "svelte";
  import { FocusScope, Portal } from "sveltetv/primitives";
  import { fade, fly } from "sveltetv/transition";
  import { expoOut } from "svelte/easing";
  import SettingsRow from "$components/SettingsRow.svelte";
  import { sideSheet } from "$motion";
  import { color, OVERLAY_Z, richMotion, SCREEN, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";

  interface Props {
    title: string;
    subtitle?: string;
    onDismiss: () => void;
    children?: Snippet;
    choices?: SheetChoice[];
    value?: string;
    onPick?: (value: string) => void;
    portalled?: boolean;
    onKeyPress?: FocusNode["onKeyPress"];
    fallbackFocus?: () => ElementNode | undefined;
    page?: string;
    selected?: number;
  }

  let { title, subtitle, onDismiss, children, choices, value, onPick, portalled = true, onKeyPress, fallbackFocus, page, selected }: Props = $props();
  let list = $state.raw<ElementNode>();
  const panelWidth = $derived(choices ? 720 : SHEET_WIDTH);
  const top = $derived(subtitle ? 168 : 128);
  const width = $derived(panelWidth - 2 * SHEET_PAD);
  const height = $derived(SCREEN.height - top - 56);
  const choiceIndex = $derived(Math.max(0, choices?.findIndex((item) => item.value === value) ?? 0));
  // Snippet callers can use lifted buttons; plain choice rows fit the clip exactly.
  const liftX = $derived(choices ? 0 : 28);
  const liftY = $derived(choices ? 0 : 12);
  const consume = () => true;
  const revealScrim = (node: ElementNode) => richMotion() ? fade(node, { duration: sideSheet.scrim, easing: expoOut }) : {};
  function revealPanel(node: ElementNode) {
    if (!richMotion()) return {};
    // Keep the focused row legible from frame one, even while the panel is moving.
    return fly(node, { x: sideSheet.travel, duration: sideSheet.duration, opacity: 0.8, easing: expoOut });
  }
</script>

{#snippet panel()}
  <FocusScope width={SCREEN.width} height={SCREEN.height} zIndex={OVERLAY_Z}
    {onDismiss} {fallbackFocus} {onKeyPress}
    initialFocus={() => choices ? list : list?.children.filter(isElementNode).find((child) => child.autofocus && !child.skipFocus) ?? list}
    onLeft={consume} onRight={consume} onUp={consume} onDown={consume}>
    <view width={SCREEN.width} height={SCREEN.height} zIndex={OVERLAY_Z} color={0x030406b8} skipFocus
      in:revealScrim|global />
    <view x={SCREEN.width - panelWidth} width={panelWidth} height={SCREEN.height} zIndex={OVERLAY_Z + 1} color={0x16181eff}
      in:revealPanel|global>
      <Text x={SHEET_PAD} y={56} {width} contain="width" maxLines={1}
        fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{title}</Text>
      {#if subtitle}
        <Text x={SHEET_PAD} y={104} {width} contain="width" maxLines={1} fontSize={22} color={color.text3}>{subtitle}</Text>
      {/if}
      <View x={SHEET_PAD - liftX} y={top - liftY} width={width + 2 * liftX} height={height + 2 * liftY} clipping forwardFocus={0}>
        {#key page}
          <Column ref={(node) => { list = node; }} x={liftX} y={liftY} {width} {height} gap={choices ? 4 : 8} scroll="auto" selected={selected ?? (choices ? choiceIndex : undefined)}>
            {#if choices}
              {#each choices as item, index (item.value)}
                <SettingsRow kind="choice" {width} id={item.id} label={item.label} detail={item.hint} more={item.more}
                  selected={item.on ?? item.value === value} autofocus={page !== undefined && index === choiceIndex}
                  onPress={() => onPick?.(item.value)} />
              {/each}
            {:else}
              {@render children?.()}
            {/if}
          </Column>
        {/key}
      </View>
    </view>
  </FocusScope>
{/snippet}

{#if portalled}
  <Portal>{@render panel()}</Portal>
{:else}
  {@render panel()}
{/if}
