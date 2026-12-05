// SPDX-License-Identifier: AGPL-3.0-only
//
// What the Keyboard is typing into, with the caret where the next letter lands. A long
// value slides left to keep the caret in view.

import { createSignal, Show } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
import type { IconName } from "$lib/icons.generated.js";
import { color, radius, type, weight } from "../theme.js";
import Icon from "$components/Icon.js";

const CARET = 3;

interface TextFieldProps extends NodeProps {
  value: string;
  placeholder?: string;
  secret?: boolean;
  /** Where typing goes right now. */
  active: boolean;
  /** Holding focus, for a field that's chosen before it's typed into. */
  focused?: boolean;
  /** Where the next letter lands: the end unless the Keyboard says otherwise. */
  caret?: number;
  width: number;
  height: number;
  fontSize?: number;
  icon?: IconName;
}

export default function TextField(props: TextFieldProps) {
  // Drawn as the text before the caret and the text after it, each measuring itself, so
  // the caret sits between them without guessing at a width.
  const [beforeWidth, setBeforeWidth] = createSignal(0);
  const pad = () => (props.icon ? 80 : 24);
  const inner = () => props.width - pad() - 24;
  const shown = () => (props.secret ? "•".repeat(props.value.length) : props.value);
  const at = () => Math.max(0, Math.min(props.caret ?? props.value.length, props.value.length));
  const before = () => shown().slice(0, at());
  const after = () => shown().slice(at());
  const size = () => props.fontSize ?? type.body;
  const caretX = () => (before() ? beforeWidth() : 0);
  const slide = () => Math.min(0, inner() - caretX() - CARET);
  return (
    <view {...props} borderRadius={radius.m} color={color.surface2} border={{ width: 3, color: props.focused ? color.light : props.active ? color.focus : color.line }}>
      <Show when={props.icon}>
        <Icon name={props.icon!} size={36} x={26} y={(props.height - 36) / 2} color={color.text3} />
      </Show>
      <view x={pad()} width={inner()} height={props.height} clipping>
        <Show when={shown()} fallback={<text height={props.height} lineHeight={props.height} fontSize={size()} color={color.text3}>{props.placeholder ?? ""}</text>}>
          <Show when={before()}>
            <text x={slide()} height={props.height} lineHeight={props.height} fontSize={size()} fontWeight={weight.regular} onEvent={{ loaded: (_node, event) => { if (event) setBeforeWidth(event.dimensions.w); } }}>{before()}</text>
          </Show>
          <Show when={after()}>
            <text x={slide() + caretX() + CARET + 2} height={props.height} lineHeight={props.height} fontSize={size()} fontWeight={weight.regular}>{after()}</text>
          </Show>
        </Show>
        <Show when={props.active}>
          <view x={slide() + caretX() + 1} y={(props.height - size() * 1.25) / 2} width={CARET} height={size() * 1.25} borderRadius={1} color={color.accent} />
        </Show>
      </view>
    </view>
  );
}
