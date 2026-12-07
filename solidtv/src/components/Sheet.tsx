// SPDX-License-Identifier: AGPL-3.0-only
//
// A panel of choices from the right: versions, audio, subtitles, the player's
// settings. Takes focus while it's open and gives it back to whatever opened it,
// which stays the page's place.

import { Column } from "@solidtv/solid/primitives";
import { activeElement, type ElementNode } from "@solidtv/solid";
import { createSignal, Index, onCleanup, onMount, Show, untrack } from "solid-js";
import type { Choice } from "$tracks";
import { enter, leave } from "$lib/motion.js";
import { color, ease, motion, radius, SCREEN, type, weight } from "../theme.js";
import Icon from "$components/Icon.js";

const WIDTH = 720;
const ROW = 92;
// The web's side sheet (ui/Dialog.svelte): in from 48 to the right, its scrim fading.
const SLIDE = 48;
const IN = { duration: 360, easing: ease.out };
const OUT = { duration: 220, easing: ease.out };
const SCRIM = { duration: 200, easing: ease.out };

/** `more` opens another sheet, drawn with a caret; `on` ticks a choice regardless of `value`. */
export type SheetChoice = Choice & { more?: boolean; on?: boolean };

function Option(props: { choice: SheetChoice; selected: boolean; onEnter: () => boolean }) {
  const [focused, setFocused] = createSignal(false);
  const hint = () => props.choice.hint ?? "";
  return (
    <view
      width={WIDTH - 80}
      height={ROW}
      borderRadius={radius.m}
      color={focused() ? color.light : color.clear}
      transition={{ color: motion.fast }}
      onFocusChanged={setFocused}
      onEnter={props.onEnter}
    >
      <text x={24} y={hint() ? 12 : 26} width={WIDTH - 180} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={focused() ? color.lightInk : color.text}>{props.choice.label}</text>
      <Show when={hint()}>
        <text x={24} y={50} width={WIDTH - 180} contain="width" maxLines={1} fontSize={22} color={focused() ? 0x0b0c0fb3 : color.text3}>{hint()}</text>
      </Show>
      <Show when={props.selected}>
        <Icon name="check" size={32} x={WIDTH - 80 - 56} y={30} color={focused() ? color.lightInk : color.accent} />
      </Show>
      <Show when={props.choice.more}>
        <Icon name="caret-right" size={30} x={WIDTH - 80 - 54} y={31} color={focused() ? color.lightInk : color.text3} />
      </Show>
    </view>
  );
}

/**
 * `returnTo` takes focus back when the sheet closes, for sheets that open from one another.
 * `subtitle` is a line under the title, saying what the choices are about.
 */
export default function Sheet(props: { title: string; subtitle?: string; choices: SheetChoice[]; value: string; onPick: (value: string) => void; onClose: () => void; returnTo?: ElementNode }) {
  let list: ElementNode | undefined;
  const previous = untrack(() => props.returnTo ?? (activeElement() as ElementNode | undefined));
  const selected = Math.max(0, props.choices.findIndex((choice) => choice.value === props.value));
  const top = untrack(() => (props.subtitle ? 168 : 128));
  onMount(() => list?.setFocus());
  onCleanup(() => { if (previous && !previous.destroyed) previous.setFocus(); });
  let scrim: ElementNode | undefined;
  let panel: ElementNode | undefined;
  // Back slides it away first. A pick acts at once, and the sheet goes with it: holding
  // what was chosen for an exit would make the viewer wait.
  let closing = false;
  const back = () => {
    if (closing) return true;
    closing = true;
    void Promise.all([leave(scrim, { alpha: 0 }, OUT), leave(panel, { alpha: 0, dx: SLIDE }, OUT), leave(list, { alpha: 0, dx: SLIDE }, OUT)]).then(() => props.onClose());
    return true;
  };
  return (
    <view width={SCREEN.width} height={SCREEN.height} zIndex={150} aside onBack={back} onLeft={() => true} onRight={() => true} onUp={() => true} onDown={() => true} forwardFocus={2}>
      {/* On these quads, not just a parent: only a quad with a zIndex draws over text queued before it. */}
      <view ref={(node: ElementNode) => { scrim = node; enter(node, { alpha: 0 }, SCRIM); }} width={SCREEN.width} height={SCREEN.height} zIndex={150} color={0x030406b8} />
      <view ref={(node: ElementNode) => { panel = node; enter(node, { alpha: 0, dx: SLIDE }, IN); }} x={SCREEN.width - WIDTH} width={WIDTH} height={SCREEN.height} zIndex={150} color={0x16181eff}>
        <text x={40} y={56} width={WIDTH - 80} contain="width" maxLines={1} fontSize={type.lead} fontWeight={weight.semibold}>{props.title}</text>
        <Show when={props.subtitle}>
          <text x={40} y={104} width={WIDTH - 80} contain="width" maxLines={1} fontSize={22} color={color.text3}>{props.subtitle}</text>
        </Show>
      </view>
      <Column ref={(node: ElementNode) => { list = node; enter(node, { alpha: 0, dx: SLIDE }, IN); }} x={SCREEN.width - WIDTH + 40} y={top} width={WIDTH - 80} height={SCREEN.height - top - 56} zIndex={151} selected={selected} gap={4} scroll="auto" clipping>
        {/* Index, not For: a choice whose label changes while open keeps its row, and focus. */}
        <Index each={props.choices}>
          {(choice) => <Option choice={choice()} selected={choice().on ?? choice().value === props.value} onEnter={() => { if (!closing) props.onPick(choice().value); return true; }} />}
        </Index>
      </Column>
    </view>
  );
}
