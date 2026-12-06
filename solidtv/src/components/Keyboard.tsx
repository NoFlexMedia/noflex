// SPDX-License-Identifier: AGPL-3.0-only
//
// The on-screen keyboard, for every field on every remote. A hardware keyboard
// works too while it's on screen, which is how you'd want to type a password if
// the TV has one.

import { makeEventListener } from "@solid-primitives/event-listener";
import { chainRefs, Column } from "@solidtv/solid/primitives";
import { createEffect, createSignal, For, Index, on, Show } from "solid-js";
import type { ElementNode, NodeProps } from "@solidtv/solid";
import type { IconName } from "$lib/icons.generated.js";
import { color, motion, radius, type, weight } from "../theme.js";
import Icon from "$components/Icon.js";
import KeyRow from "$components/KeyRow.js";

type Layer = "lower" | "upper" | "symbols";

const LAYERS: Record<Layer, string[]> = {
  lower: ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm._@"],
  upper: ["1234567890", "QWERTYUIOP", "ASDFGHJKL-", "ZXCVBNM._@"],
  symbols: ["1234567890", "!@#$%^&*()", "/\\:;?=+'\"~", "[]{}<>,|`_"],
};

const KEY = 76;
const GAP = 8;
export const KEYBOARD_WIDTH = KEY * 10 + GAP * 9;
export const KEYBOARD_HEIGHT = (KEY + GAP) * 5;
/** What a row of shortcuts adds above the keys. */
export const SHORTCUTS_HEIGHT = KEY + GAP;

function Key(props: NodeProps & { label?: string; icon?: IconName; span?: number; small?: boolean; active?: boolean }) {
  const [focused, setFocused] = createSignal(false);
  const width = () => KEY * (props.span ?? 1) + GAP * ((props.span ?? 1) - 1);
  const ink = () => (focused() ? color.lightInk : props.active ? color.accent : color.text);
  return (
    <view
      {...props}
      width={width()}
      height={KEY}
      borderRadius={radius.s}
      color={focused() ? color.light : color.surface2}
      scale={focused() ? 1.08 : 1}
      zIndex={focused() ? 2 : 1}
      transition={{ scale: motion.fast, color: motion.fast }}
      onFocusChanged={setFocused}
    >
      <Show when={props.icon}>
        <Icon name={props.icon!} size={36} x={(width() - 36) / 2} y={(KEY - 36) / 2} color={ink()} />
      </Show>
      <Show when={props.label}>
        <text width={width()} height={KEY} lineHeight={KEY} contain="both" textAlign="center" fontSize={props.span || props.small ? type.caption : type.body} fontWeight={weight.semibold} color={ink()}>{props.label}</text>
      </Show>
    </view>
  );
}

interface KeyboardProps extends NodeProps {
  value: string;
  onChange: (value: string) => void;
  /** What the last key says, and does. */
  submitLabel?: string;
  onSubmit?: () => void;
  /** A real keyboard's Tab: the next field along, or the last one with Shift. */
  onTab?: (back: boolean) => void;
  /** Where the next letter lands, for the field to draw its caret there. */
  onCaret?: (index: number) => void;
  /**
   * Whole pieces of text to type in one press, in a row above the keys. Given at all, the
   * row keeps its space while empty, so the keys don't move as it changes.
   */
  shortcuts?: string[];
  /** Dictation, where the host can listen: a key beside Backspace. */
  onVoice?: () => void;
}

export default function Keyboard(props: KeyboardProps) {
  let keyboard: ElementNode | undefined;
  const [layer, setLayer] = createSignal<Layer>("lower");
  const [caret, setCaret] = createSignal(props.value.length);
  // A value this didn't type, as when the page switches fields, puts the caret at its end.
  let typed = props.value;
  createEffect(on(() => props.value, (value) => { if (value !== typed) { typed = value; setCaret(value.length); } }));
  createEffect(() => props.onCaret?.(caret()));

  const edit = (value: string, at: number) => {
    typed = value;
    setCaret(at);
    props.onChange(value);
  };
  const at = () => Math.min(caret(), props.value.length);
  const insert = (text: string) => edit(props.value.slice(0, at()) + text + props.value.slice(at()), at() + text.length);
  const type_ = (text: string) => {
    insert(text);
    if (layer() === "upper") setLayer("lower");
  };
  const erase = () => { if (at() > 0) edit(props.value.slice(0, at() - 1) + props.value.slice(at()), at() - 1); };
  const move = (by: number) => setCaret(Math.max(0, Math.min(props.value.length, at() + by)));
  const shortcut = (text: string, index: number) => {
    insert(text);
    // The row follows what's typed, and may no longer have the key that was pressed; a
    // removed key still counts as focused, so ask by position.
    queueMicrotask(() => {
      const left = props.shortcuts?.length ?? 0;
      if (index < left || !keyboard) return;
      // The last one left, or with none, the keys below. Measured from a removed key,
      // the row itself would find nothing to take focus.
      const row = keyboard.children[0];
      if (left && row) {
        row.selected = left - 1;
        (row.children[left - 1] as ElementNode | undefined)?.setFocus();
      } else {
        keyboard.setFocus();
      }
    });
  };

  // A real keyboard, on a computer or plugged into a TV. In the capture phase, so its
  // keys are spoken for before focus treats Backspace as Back or Enter as this key press.
  let typing = false;
  const claim = (event: KeyboardEvent) => { event.preventDefault(); event.stopPropagation(); };
  makeEventListener(document as unknown as EventTarget, "keydown", ((event: KeyboardEvent) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const key = event.key;
    if (key === "Tab") {
      if (props.onTab) { props.onTab(event.shiftKey); claim(event); }
    } else if (key === "Backspace" || key === "Delete") {
      // The Siri Remote's Menu arrives as Backspace. An empty field lets it be Back.
      if (__TARGET__ !== "nativescript" && props.value) { typing = true; erase(); claim(event); }
    } else if (key === "Enter") {
      if (typing && props.onSubmit) { props.onSubmit(); claim(event); }
    } else if (key?.length === 1) {
      typing = true;
      insert(key);
      claim(event);
    } else {
      typing = false;
    }
  }) as EventListener, { capture: true });

  return (
    <Column
      {...props}
      ref={chainRefs((node: ElementNode) => { keyboard = node; }, props.ref)}
      width={KEYBOARD_WIDTH}
      height={KEYBOARD_HEIGHT + (props.shortcuts ? SHORTCUTS_HEIGHT : 0)}
      // Arriving, focus starts on the keys rather than the shortcuts.
      selected={props.shortcuts ? 1 : 0}
      gap={GAP}
      scroll="none"
    >
      <Show when={props.shortcuts}>
        {(shortcuts) => (
          <KeyRow width={KEYBOARD_WIDTH} height={KEY} gap={GAP} skipFocus={!shortcuts().length}>
            <Index each={shortcuts()}>{(text, index) => <Key label={text()} span={2} onEnter={() => { shortcut(text(), index); return true; }} />}</Index>
          </KeyRow>
        )}
      </Show>
      <For each={LAYERS[layer()]}>
        {(row) => (
          <KeyRow width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
            <For each={row.split("")}>{(letter) => <Key label={letter} onEnter={() => { type_(letter); return true; }} />}</For>
          </KeyRow>
        )}
      </For>
      <KeyRow width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
        <Key icon="arrow-up" active={layer() === "upper"} onEnter={() => { setLayer(layer() === "upper" ? "lower" : "upper"); return true; }} />
        <Key label={layer() === "symbols" ? "abc" : "#+="} small onEnter={() => { setLayer(layer() === "symbols" ? "lower" : "symbols"); return true; }} />
        <Key icon="caret-left" onEnter={() => { move(-1); return true; }} />
        <Key icon="caret-right" onEnter={() => { move(1); return true; }} />
        <Key label="Space" span={2} onEnter={() => { type_(" "); return true; }} />
        <Key icon="backspace" onEnter={() => { erase(); return true; }} />
        <Show when={props.onVoice}>
          <Key icon="microphone" onEnter={() => { props.onVoice?.(); return true; }} />
        </Show>
        <Show when={props.onSubmit} fallback={<Key label="Clear" span={props.onVoice ? 2 : 3} onEnter={() => { edit("", 0); return true; }} />}>
          <Key label={props.submitLabel ?? "Done"} span={props.onVoice ? 2 : 3} active onEnter={() => { props.onSubmit?.(); return true; }} />
        </Show>
      </KeyRow>
    </Column>
  );
}
