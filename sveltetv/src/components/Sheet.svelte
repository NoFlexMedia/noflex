<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  import type { Choice } from "$tracks";

  export type SheetChoice = Choice & { more?: boolean; on?: boolean; id?: string };
</script>

<script lang="ts">
  import { activeElement, Column, isElementNode, Text, View, type ElementNode, type FocusNode, type OnEvent } from "svelte-tv-native";
  import type { Snippet } from "svelte";
  import { FocusScope, Portal } from "svelte-tv-native/primitives";
  import { fade, fly } from "svelte-tv-native/transition";
  import { expoOut } from "svelte/easing";
  import SettingsRow from "$components/SettingsRow.svelte";
  import { sideSheet } from "$motion";
  import { color, OVERLAY_Z, richMotion, SCREEN, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";

  interface Props {
    title: string;
    /** Under the title; wraps to three lines, and the list starts below it. */
    subtitle?: string;
    /** A note above the list, outside it, so scrolling never tucks it under the header. */
    note?: string;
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

  let { title, subtitle, note, onDismiss, children, choices, value, onPick, portalled = true, onKeyPress, fallbackFocus, page, selected }: Props = $props();
  let list = $state.raw<ElementNode>();
  const panelWidth = $derived(choices ? 720 : SHEET_WIDTH);
  // The header grows with what it says: each wrapped line is measured, never guessed.
  const LINE = 32;
  let subtitleHeight = $state(LINE);
  let noteHeight = $state(2 * 34);
  const measure = (set: (height: number) => void): OnEvent => ({
    loaded: (_node, event) => { if (event?.type === "text") set(Math.ceil(event.dimensions.h)); },
  });
  const noteY = $derived(subtitle ? 104 + subtitleHeight + 16 : 112);
  const top = $derived(note ? noteY + noteHeight + 24 : subtitle ? 136 + subtitleHeight : 128);
  const width = $derived(panelWidth - 2 * SHEET_PAD);
  const height = $derived(SCREEN.height - top - 56);
  const choiceIndex = $derived(Math.max(0, choices?.findIndex((item) => item.value === value) ?? 0));
  // Snippet callers can use lifted buttons; plain choice rows fit the clip exactly.
  const liftX = $derived(choices ? 0 : 28);
  const liftY = $derived(choices ? 0 : 12);
  const consume = () => true;
  // A child taking focus by `autofocus` doesn't move the column's selection, and Up or Down then starts from nowhere.
  function follow(column: ElementNode) {
    const focused = activeElement();
    const index = column.children.findIndex((child) => { for (let node: ElementNode | undefined = focused; node; node = node.parent) if (node === child) return true; return false; });
    if (index >= 0) column.selected = index;
  }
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
        <Text x={SHEET_PAD} y={104} {width} contain="width" maxLines={3} lineHeight={LINE} fontSize={22} color={color.text3}
          onEvent={measure((height) => { subtitleHeight = height; })}>{subtitle}</Text>
      {/if}
      {#if note}
        <Text x={SHEET_PAD} y={noteY} {width} contain="width" maxLines={3} lineHeight={34} fontSize={22} color={color.text2}
          onEvent={measure((height) => { noteHeight = height; })}>{note}</Text>
      {/if}
      <View x={SHEET_PAD - liftX} y={top - liftY} width={width + 2 * liftX} height={height + 2 * liftY} clipping forwardFocus={0}>
        {#key page}
          <Column ref={(node) => { list = node; }} x={liftX} y={liftY} {width} {height} gap={choices ? 4 : 8} scroll="auto" selected={selected ?? (choices ? choiceIndex : undefined)}
            onFocusChanged={(has) => { if (has && !choices && list) { const column = list; queueMicrotask(() => follow(column)); } }}>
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
