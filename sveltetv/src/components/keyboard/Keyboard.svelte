<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  const KEY = 76;
  const GAP = 8;
  export const KEYBOARD_WIDTH = (KEY + GAP) * 10 - GAP;
  export const KEYBOARD_HEIGHT = (KEY + GAP) * 5;
  export const SHORTCUTS_HEIGHT = KEY + GAP;
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { activeElement, Column, isElementNode, type ElementNode, type ViewProps } from "svelte-tv-native";
  import { suppressKeyUntilRelease } from "svelte-tv-native/focusManager";
  import EntryKey from "./EntryKey.svelte";
  import KeyRow from "./KeyRow.svelte";
  import { shortcutsFor, textKeys, type InputKind } from "./input.js";

  let { value, onChange, onCaret, input = "text", submitLabel = "Done", onSubmit, onTab,
    disabled = false, ...props }: ViewProps & {
    value: string;
    onChange: (value: string) => void;
    onCaret: (index: number) => void;
    input?: InputKind;
    submitLabel?: string;
    onSubmit?: () => void;
    onTab?: (back: boolean) => void;
    disabled?: boolean;
  } = $props();

  const LAYERS = {
    lower: ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm._@"],
    upper: ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM._@"],
    symbols: ["1234567890", "!@#$%^&*()", "/\\:;?=+'\"~", "[]{}<>,|`_"],
  };
  let layer = $state<keyof typeof LAYERS>("lower");
  let keyboard: ElementNode | undefined;
  let shortcutRow: ElementNode | undefined;
  let numberRow: ElementNode | undefined;
  let edit = $state.raw<{ value: string; input: InputKind; index: number }>();
  const at = $derived(edit?.value === value && edit.input === input ? edit.index : value.length);
  const shortcuts = $derived(shortcutsFor(input, value));
  const span = (count: number) => (KEY + GAP) * count - GAP;

  $effect(() => {
    const current = edit;
    if (current && (current.value !== value || current.input !== input)) edit = undefined;
  });
  $effect(() => { const position = at; untrack(() => onCaret(position)); });

  /**
   * `resume`: back on the key focus last left from, for a return from beside the keyboard.
   * Otherwise each row picks the key under where focus comes from, which suits Up and Down,
   * but from something laid over another column it lands on a key the viewer never left.
   */
  export function focus(resume = false) {
    const row = resume ? keyboard?.children[keyboard.selected ?? 0] : undefined;
    const key = row && isElementNode(row) ? row.children[row.selected ?? 0] : undefined;
    if (key && isElementNode(key) && !key.skipFocus) key.setFocus();
    else keyboard?.setFocus();
  }

  function change(next: string, index: number) {
    if (disabled) return;
    const focused = activeElement();
    if (shortcutRow && focused) {
      const slot = shortcutRow.children.indexOf(focused);
      const count = shortcutsFor(input, next)?.length ?? 0;
      // Keep focus on a surviving suggestion, or put it back on the number row.
      if (slot >= count) {
        if (count) shortcutRow.children[count - 1]?.setFocus();
        else numberRow?.setFocus();
      }
    }
    edit = { value: next, input, index };
    onChange(next);
  }

  function insert(text: string) { change(value.slice(0, at) + text + value.slice(at), at + text.length); }
  function press(text: string) {
    insert(text);
    if (!disabled && layer === "upper") layer = "lower";
  }
  function erase() {
    if (at > 0) change(value.slice(0, at - 1) + value.slice(at), at - 1);
  }
  function move(by: number) {
    edit = { value, input, index: Math.max(0, Math.min(value.length, at + by)) };
  }

  const hardware = textKeys({
    accepts: () => true,
    insert,
    erase: () => { if (!value) return false; erase(); return true; },
    submit: untrack(() => onSubmit ? () => onSubmit?.() : undefined),
    tab: untrack(() => onTab ? (back) => onTab?.(back) : undefined),
  });
  export function captureKey(event: KeyboardEvent) { return !disabled && hardware(event); }
</script>

<Column {...props} ref={(node) => { keyboard = node; }} width={KEYBOARD_WIDTH}
  height={KEYBOARD_HEIGHT + (shortcuts ? SHORTCUTS_HEIGHT : 0)} gap={GAP} scroll="none" selected={shortcuts ? 1 : 0}>
  {#if shortcuts}
    <KeyRow id="keyboard-shortcuts" ref={(node) => { shortcutRow = node; }} width={KEYBOARD_WIDTH} height={KEY} gap={GAP} skipFocus={!shortcuts.length}>
      {#each shortcuts as text, index (index)}
        <EntryKey id={`shortcut-${index}`} label={text} width={span(2)} small onPress={(event) => {
          if (event.repeat) return;
          suppressKeyUntilRelease(event);
          insert(text);
        }} />
      {/each}
    </KeyRow>
  {/if}
  {#each LAYERS[layer] as letters, row (row)}
    <KeyRow id={`key-row-${row}`} ref={(node) => { if (!row) numberRow = node; }} width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
      {#each Array.from(letters) as letter, column (column)}
        <EntryKey id={`key-${row}-${column}`} label={letter} onPress={() => press(letter)} />
      {/each}
    </KeyRow>
  {/each}
  <KeyRow id="keyboard-edit" width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
    <EntryKey id="shift" label="Shift" icon="arrow-up" tone={layer === "upper" ? "accent" : "normal"} onPress={() => { layer = layer === "upper" ? "lower" : "upper"; }} />
    <EntryKey id="symbols" label={layer === "symbols" ? "abc" : "#+="} small onPress={() => { layer = layer === "symbols" ? "lower" : "symbols"; }} />
    <EntryKey id="caret-left" label="Caret left" icon="caret-left" onPress={() => move(-1)} />
    <EntryKey id="caret-right" label="Caret right" icon="caret-right" onPress={() => move(1)} />
    <EntryKey id="space" label="Space" width={span(2)} small onPress={() => press(" ")} />
    <EntryKey id="erase" label="Delete" icon="backspace" onPress={erase} />
    {#if onSubmit}
      <EntryKey id="submit" label={submitLabel} width={span(3)} small tone="accent" onPress={() => onSubmit?.()} />
    {:else}
      <EntryKey id="clear" label="Clear" width={span(3)} small onPress={() => change("", 0)} />
    {/if}
  </KeyRow>
</Column>
