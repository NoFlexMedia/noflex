<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  export interface QuickChoice {
    value: string;
    label: string;
    /** Dim, at the row's right: a choice's detail, or a page's current pick. */
    hint?: string;
    /** Ticked. Defaults to being the menu's `value`. */
    on?: boolean;
    /** Opens a page of this menu (a caret, and Right opens it too). */
    more?: boolean;
    icon?: string;
  }

  export const QUICK_MENU_WIDTH = 600;
  const ROW = 68;
  const GAP = 4;
  const PAD = 10;
  const HEADER = 52;
  const HINT = 300;

  /** The panel's height for `rows` choices under a header, capped at `max`. */
  export const quickMenuHeight = (rows: number, max: number) => Math.min(max, PAD * 2 + HEADER + rows * ROW + Math.max(0, rows - 1) * GAP);
</script>

<script lang="ts">
  import type { Snippet } from "svelte";
  import { Column, Text, View, type ElementNode, type FocusNode } from "svelte-tv-native";
  import { FocusScope } from "svelte-tv-native/primitives";
  import { fly } from "svelte-tv-native/transition";
  import { expoOut } from "svelte/easing";
  import Icon from "$components/Icon.svelte";
  import { color, duration, motion, OVERLAY_Z, radius, richMotion, SCREEN, type, weight } from "$theme";

  interface Props {
    /** The trigger's centre; the panel centres over it, kept inside the gutters. */
    anchor: number;
    /** Where the panel's bottom edge sits. */
    bottom: number;
    /** The most the panel may grow upward. */
    maxHeight: number;
    gutter: number;
    title: string;
    /** A page of the menu: its title is a row that goes back, as Left does. */
    back?: () => void;
    choices: QuickChoice[];
    /** A page that isn't a list of choices, `height` tall and given its width; a node of it takes `autofocus`. */
    body?: { height: number; content: Snippet<[number]> };
    value: string;
    onPick: (value: string) => void;
    onDismiss: () => void;
    onKeyPress: FocusNode["onKeyPress"];
    fallbackFocus: () => ElementNode | undefined;
  }

  let { anchor, bottom, maxHeight, gutter, title, back, choices, body, value, onPick, onDismiss, onKeyPress, fallbackFocus }: Props = $props();
  let list = $state.raw<ElementNode>();

  const width = QUICK_MENU_WIDTH;
  const inner = width - PAD * 2;
  const height = $derived(body ? Math.min(maxHeight, PAD * 2 + HEADER + body.height) : quickMenuHeight(choices.length, maxHeight));
  const x = $derived(Math.max(gutter, Math.min(SCREEN.width - gutter - width, anchor - width / 2)));
  const y = $derived(bottom - height);
  const listHeight = $derived(height - PAD * 2 - HEADER);
  // Focus starts on `value`'s row: the pick, or in Settings the row last opened.
  const current = $derived(Math.max(0, choices.findIndex((item) => item.value === value)));
  const consume = () => true;
  const tint = { color: motion.fast };

  // Popped from the trigger as the web's menus are; a page slides in from the side it was opened toward.
  const pop = (node: ElementNode) => richMotion() ? fly(node, { y: 18, duration: duration.fast, opacity: 0, easing: expoOut }) : {};
  const turn = (node: ElementNode) => richMotion() ? fly(node, { x: back ? 28 : -28, duration: duration.fast, opacity: 0, easing: expoOut }) : {};

  // Keyed by page too: a page's rows replace the last one's, and focus with them.
  let focusedRow = $state("");
  let backFocused = $state(false);
</script>

<FocusScope width={SCREEN.width} height={SCREEN.height} zIndex={OVERLAY_Z}
  {onDismiss} {fallbackFocus} {onKeyPress} initialFocus={() => list}
  onLeft={() => { back?.(); return true; }} onRight={consume} onUp={consume} onDown={consume}>
  <view {x} {y} {width} {height} zIndex={OVERLAY_Z} in:pop|global>
    <view x={8} y={24} width={width - 16} height={height - 24} borderRadius={radius.l} color={0x00000001}
      shadow={{ color: 0x000000b3, x: 0, y: 18, blur: 48, spread: -6 }} skipFocus />
    <view {width} {height} borderRadius={radius.l} color={0x16181ef5} border={{ width: 2, color: color.lineStrong }} skipFocus />
    {#key title}
      <!-- One column, so Up from a page's first choice reaches the row that goes back. -->
      <view x={PAD} y={PAD} width={inner} height={height - PAD * 2} in:turn>
      <Column width={inner} height={height - PAD * 2} gap={0} scroll="none" selected={back ? 1 : 0}>
        {#if back}
          <View width={inner} height={HEADER} borderRadius={radius.s} color={backFocused ? color.focus : color.clear}
            transition={richMotion() ? tint : undefined} announce={`Back from ${title}`}
            onFocusChanged={(has) => { backFocused = has; }} onEnter={() => { back?.(); return true; }}>
            <Icon name="caret-left" size={26} x={14} y={(HEADER - 26) / 2} color={backFocused ? color.lightInk : color.text} />
            <Text x={52} width={inner - 70} height={HEADER} lineHeight={HEADER} contain="width" maxLines={1}
              fontSize={type.caption} fontWeight={weight.semibold} color={backFocused ? color.lightInk : color.text}>{title}</Text>
          </View>
        {:else}
          <view width={inner} height={HEADER} skipFocus>
            <Text x={16} width={inner - 32} height={HEADER} lineHeight={HEADER} contain="width" maxLines={1}
              fontSize={18} fontWeight={weight.semibold} letterSpacing={2} color={color.text3}>{title.toUpperCase()}</Text>
          </view>
        {/if}
        {#if body}
          <View bind:ref={list} width={inner} height={listHeight} forwardFocus={0}>
            {@render body.content(inner)}
          </View>
        {:else}
        <View width={inner} height={listHeight} clipping forwardFocus={0}>
          <Column ref={(node) => { list = node; }} width={inner} height={listHeight} gap={GAP} scroll="auto" selected={current}>
            {#each choices as item, index (item.value)}
              {@const key = `${title}:${item.value}`}
              {@const focused = focusedRow === key}
              {@const ticked = item.on ?? item.value === value}
              {@const ink = focused ? color.lightInk : ticked ? color.text : color.text2}
              <View width={inner} height={ROW} borderRadius={radius.s} color={focused ? color.focus : color.clear} autofocus={index === current}
                transition={richMotion() ? tint : undefined} announce={item.hint ? `${item.label}, ${item.hint}` : item.label}
                onFocusChanged={(has) => { if (has) focusedRow = key; else if (focusedRow === key) focusedRow = ""; }}
                onEnter={(event) => { if (!event?.repeat) onPick(item.value); return true; }}
                onRight={() => { if (item.more) onPick(item.value); return true; }}>
                <!-- A toggle that's on trades its glyph for the tick, as on the web. -->
                {#if ticked}
                  <Icon name="check" size={28} x={16} y={(ROW - 28) / 2} color={focused ? color.lightInk : color.accent} />
                {:else if item.icon}
                  <Icon name={item.icon} size={28} x={16} y={(ROW - 28) / 2} color={ink} />
                {/if}
                <Text x={60} width={inner - 60 - (item.hint ? HINT : 24) - (item.more ? 34 : 0)} height={ROW} lineHeight={ROW} contain="width" maxLines={1}
                  fontSize={type.caption} fontWeight={ticked || focused ? weight.semibold : weight.regular} color={ink}>{item.label}</Text>
                {#if item.hint}
                  <Text x={inner - HINT - 16 - (item.more ? 34 : 0)} width={HINT} height={ROW} lineHeight={ROW} contain="width" maxLines={1} textAlign="right"
                    fontSize={21} color={focused ? 0x0b0c0fb3 : color.text3}>{item.hint}</Text>
                {/if}
                {#if item.more}
                  <Icon name="caret-right" size={24} x={inner - 42} y={(ROW - 24) / 2} color={focused ? color.lightInk : color.text3} />
                {/if}
              </View>
            {/each}
          </Column>
        </View>
        {/if}
      </Column>
      </view>
    {/key}
  </view>
</FocusScope>
