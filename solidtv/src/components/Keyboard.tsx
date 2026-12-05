// SPDX-License-Identifier: AGPL-3.0-only
//
// The on-screen keyboard, for every field on every remote. A hardware keyboard
// works too while it's on screen, which is how you'd want to type a password if
// the TV has one.

import { makeEventListener } from "@solid-primitives/event-listener";
import { Column } from "@solidtv/solid/primitives";
import { createSignal, For, Show } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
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

function Key(props: NodeProps & { label?: string; icon?: IconName; span?: number; active?: boolean }) {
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
        <text width={width()} height={KEY} lineHeight={KEY} contain="both" textAlign="center" fontSize={props.span ? type.caption : type.body} fontWeight={weight.semibold} color={ink()}>{props.label}</text>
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
}

export default function Keyboard(props: KeyboardProps) {
  const [layer, setLayer] = createSignal<Layer>("lower");
  const type_ = (text: string) => {
    props.onChange(props.value + text);
    if (layer() === "upper") setLayer("lower");
  };
  const erase = () => props.onChange(props.value.slice(0, -1));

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
      props.onChange(props.value + key);
      claim(event);
    } else {
      typing = false;
    }
  }) as EventListener, { capture: true });

  return (
    <Column
      {...props}
      width={KEYBOARD_WIDTH}
      height={KEYBOARD_HEIGHT}
      gap={GAP}
      scroll="none"
    >
      <For each={LAYERS[layer()]}>
        {(row) => (
          <KeyRow width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
            <For each={row.split("")}>{(letter) => <Key label={letter} onEnter={() => { type_(letter); return true; }} />}</For>
          </KeyRow>
        )}
      </For>
      <KeyRow width={KEYBOARD_WIDTH} height={KEY} gap={GAP}>
        <Key icon="arrow-up" active={layer() === "upper"} onEnter={() => { setLayer(layer() === "upper" ? "lower" : "upper"); return true; }} />
        <Key label={layer() === "symbols" ? "abc" : "#+="} span={2} onEnter={() => { setLayer(layer() === "symbols" ? "lower" : "symbols"); return true; }} />
        <Key label="Space" span={3} onEnter={() => { type_(" "); return true; }} />
        <Key icon="backspace" onEnter={() => { erase(); return true; }} />
        <Show when={props.onSubmit} fallback={<Key label="Clear" span={3} onEnter={() => { props.onChange(""); return true; }} />}>
          <Key label={props.submitLabel ?? "Done"} span={3} active onEnter={() => { props.onSubmit?.(); return true; }} />
        </Show>
      </KeyRow>
    </Column>
  );
}
