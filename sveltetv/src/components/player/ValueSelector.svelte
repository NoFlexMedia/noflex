<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  import { chip } from "$theme";

  /** A preset row is as wide as its chips' labels, estimated as `Button` estimates its own. */
  const PILL_GAP = 12;
  const pillWidth = (label: string) => 2 * chip.regular.insetX + Math.ceil(label.length * chip.regular.font * 0.56);

  /** Presets in rows that each fit `width`, in order. */
  export function presetRows<T>(items: readonly T[], label: (item: T) => string, width: number): T[][] {
    const rows: T[][] = [];
    let used = Infinity;
    for (const item of items) {
      const next = pillWidth(label(item));
      if (used + PILL_GAP + next > width) { rows.push([]); used = -PILL_GAP; }
      rows[rows.length - 1].push(item);
      used += PILL_GAP + next;
    }
    return rows;
  }
</script>

<script lang="ts">
  import { untrack, type Snippet } from "svelte";
  import { Row, type ElementNode } from "svelte-tv-native";
  import { nudge, STEP_REPEAT_MS, type Stepper } from "$listening";
  import Button from "$components/Button.svelte";
  import Icon from "$components/Icon.svelte";
  import { color, motion, radius, richMotion, type, weight } from "$theme";
  import PresetChip from "./PresetChip.svelte";

  /**
   * The D-pad's selector for a number: its presets first, one press away, then a
   * stepper showing the value large. On the stepper Left and Right step by
   * `stepper` (faster while held, landing on round values), and with `coarse`
   * Up and Down step by that and Back leaves for the presets; without it Up and
   * Down move between rows as anywhere else. Lives in a `Sheet`'s column.
   */
  let { width, value, format, caption, hint, presets, presetLabel, chosen, onPreset, stepper, coarse, onStep, onCommit, reset, between, autofocus = true }: {
    width: number;
    value: number;
    format: (value: number) => string;
    caption: string;
    hint: string;
    presets: readonly number[];
    presetLabel: (value: number) => string;
    /** The preset drawn as chosen, if any. */
    chosen: number | null;
    onPreset: (value: number) => void;
    stepper: Stepper;
    coarse?: Stepper;
    onStep: (value: number) => void;
    /** OK on the stepper. */
    onCommit?: (value: number) => void;
    reset?: { value: number; label: string };
    /** Rows between the presets and the stepper. */
    between?: Snippet;
    autofocus?: boolean;
  } = $props();

  const STEPPER_HEIGHT = 196;
  const rows = $derived(presetRows(presets, presetLabel, width));
  // Focus starts on the chosen preset; stepping onto one later mustn't pull focus there.
  const startOn = untrack(() => chosen);
  let firstRow = $state.raw<ElementNode>();
  let focused = $state(false);
  let held = { key: "", repeats: 0, at: 0 };
  const ink = $derived(focused ? color.lightInk : color.text);
  const dim = $derived(focused ? 0x0b0c0fb3 : color.text3);
  const transition = { color: motion.fast };

  function step(by: Stepper, direction: 1 | -1, event: KeyboardEvent | undefined, key: string) {
    const now = Date.now();
    if (event?.repeat && held.key === key) {
      // A held key repeats faster than a value can be read; let the eye keep up.
      if (now - held.at < STEP_REPEAT_MS) return true;
      held.repeats++;
    } else {
      held = { key, repeats: 0, at: now };
    }
    held.at = now;
    const next = nudge(by, value, direction, held.repeats);
    if (next !== value) onStep(next);
    return true;
  }

  function leave(event: KeyboardEvent, mapped: string | undefined) {
    if (!coarse || event.repeat || (mapped !== "Back" && mapped !== "Escape")) return false;
    firstRow?.setFocus();
    return true;
  }
</script>

{#each rows as row, index (index)}
  <Row ref={(node) => { if (index === 0) firstRow = node; }} {width} height={chip.regular.line + 2 * chip.regular.insetY} gap={PILL_GAP} scroll="none"
    autofocus={autofocus && (startOn == null ? index === 0 : row.includes(startOn))}
    selected={Math.max(0, row.findIndex((item) => item === startOn))}>
    {#each row as item (item)}
      <PresetChip label={presetLabel(item)} chosen={item === chosen} onPress={() => onPreset(item)} />
    {/each}
  </Row>
{/each}
{@render between?.()}
<view {width} height={STEPPER_HEIGHT} borderRadius={radius.l} color={focused ? color.light : color.surface2}
  transition={richMotion() ? transition : undefined} announce={`${caption}, ${format(value)}`}
  onFocusChanged={(has: boolean) => { focused = has; }}
  onLeft={(event: KeyboardEvent) => step(stepper, -1, event, "Left")} onRight={(event: KeyboardEvent) => step(stepper, 1, event, "Right")}
  onUp={coarse ? (event: KeyboardEvent) => step(coarse, 1, event, "Up") : undefined}
  onDown={coarse ? (event: KeyboardEvent) => step(coarse, -1, event, "Down") : undefined}
  onEnter={(event: KeyboardEvent) => { if (!event?.repeat) onCommit?.(value); return true; }}
  onKeyPress={leave}>
  <text x={28} y={20} width={width - 56} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={dim}>{caption}</text>
  <Icon name="caret-left" size={44} x={28} y={(STEPPER_HEIGHT - 44) / 2} color={value <= stepper.min ? dim : ink} />
  <text x={96} y={58} width={width - 192} contain="width" maxLines={1} textAlign="center" fontSize={type.display - 12} lineHeight={84}
    fontWeight={weight.bold} color={ink}>{format(value)}</text>
  <Icon name="caret-right" size={44} x={width - 72} y={(STEPPER_HEIGHT - 44) / 2} color={value >= stepper.max ? dim : ink} />
  <text x={28} y={STEPPER_HEIGHT - 42} width={width - 56} contain="width" maxLines={1} textAlign="center" fontSize={21} color={dim}>{hint}</text>
</view>
{#if reset}
  <Row {width} height={64} gap={PILL_GAP} scroll="none">
    <Button label={reset.label} icon="arrow-counter-clockwise" disabled={value === reset.value} onPress={() => onStep(reset.value)} />
  </Row>
{/if}
