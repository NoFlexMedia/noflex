// SPDX-License-Identifier: AGPL-3.0-only
//
// The web player's scrub rail: what's buffered, what's played, where chapters fall and
// where the skippable parts run. The knob shows while the rail is what Left and Right move,
// and grows into the seek bubble while a run of skips is counting.

import { createComputed, createSignal, For, on, onCleanup } from "solid-js";
import type { ElementNode, NodeProps } from "@solidtv/solid";
import { labelWidth } from "$components/Button.js";
import { richMotion } from "$lib/motion.js";
import { color, duration, ease, motion, type, weight } from "../../theme.js";

const HIT = 56;
const REST = 8;
const ACTIVE = 14;
const KNOB = 28;
const BUBBLE = KNOB * 2;
const BUBBLE_PAD = 20;

// The bubble grows on the spring; settling, the label fades first and the pill then
// shrinks on the ease-out. Constant objects, so a change mid-flight retargets the
// animation rather than restarting it.
const GROW = motion.spring;
const SHRINK = { duration: duration.base, easing: ease.out, delay: duration.fast };
const GROWING = { x: GROW, y: GROW, width: GROW, height: GROW, borderRadius: GROW, alpha: motion.fast };
const SETTLING = { x: SHRINK, y: SHRINK, width: SHRINK, height: SHRINK, borderRadius: SHRINK, alpha: SHRINK };
const RESTING = { alpha: motion.fast };
const SETTLE_MS = duration.fast + duration.base;

interface TimelineProps extends NodeProps {
  width: number;
  played: number;
  buffered: number;
  /** Fractions of the length where a chapter starts. */
  marks: number[];
  /** Fractions of the length each recap, intro, credits or preview runs between. */
  zones: { from: number; to: number }[];
  active: boolean;
  /** Whether a run of skips is counting, and its total; the label stays while the bubble settles. */
  bubble: boolean;
  label: string;
}

export default function Timeline(props: TimelineProps) {
  const height = () => (props.active ? ACTIVE : REST);
  const top = () => (HIT - height()) / 2;

  const [settling, setSettling] = createSignal(false);
  let settleTimer: ReturnType<typeof setTimeout> | undefined;
  // Computed, not an effect: settling has to be set before the pill's props are, or it
  // would shrink at once on the resting transition.
  createComputed(on(() => props.bubble, (shown, was) => {
    clearTimeout(settleTimer);
    setSettling(!shown && !!was && richMotion());
    if (settling()) settleTimer = setTimeout(() => setSettling(false), SETTLE_MS);
  }));
  onCleanup(() => clearTimeout(settleTimer));
  // Measured a frame late; until then, near enough for a pill that's still growing.
  const [measured, setMeasured] = createSignal(0);
  const textWidth = () => measured() || labelWidth(props.label, type.caption);
  const head = () => props.width * props.played;
  const pillWidth = () => (props.bubble ? textWidth() + BUBBLE_PAD * 2 : KNOB);
  const pillHeight = () => (props.bubble ? BUBBLE : KNOB);
  // Centred on the head, and kept on the rail.
  const pillX = () => (props.bubble ? Math.max(-head(), Math.min(props.width - head() - pillWidth(), -pillWidth() / 2)) : -KNOB / 2);
  // Under reduced motion it only fades in and out.
  const transition = () => (!richMotion() ? RESTING : props.bubble ? GROWING : settling() ? SETTLING : RESTING);
  return (
    <view {...props} width={props.width} height={HIT} skipFocus>
      <view y={top()} width={props.width} height={height()} borderRadius={height() / 2} color={0xffffff2e} transition={{ y: motion.fast, height: motion.fast }}>
        <view width={props.width * props.buffered} height={height()} borderRadius={height() / 2} color={0xffffff47} transition={{ height: motion.fast }} />
        <For each={props.zones}>
          {(zone) => <view x={props.width * zone.from} width={props.width * (zone.to - zone.from)} height={height()} color={0xffffff33} />}
        </For>
        <view width={props.width * props.played} height={height()} borderRadius={height() / 2} color={color.accent} transition={{ height: motion.fast }} />
        <For each={props.marks}>
          {(mark) => <view x={props.width * mark - 1.5} width={3} height={height()} color={0x000000a6} />}
        </For>
      </view>
      <view x={head()} width={0} height={HIT}>
        <view transition={transition()} x={pillX()} y={(HIT - pillHeight()) / 2} width={pillWidth()} height={pillHeight()} borderRadius={pillHeight() / 2} color={color.light} alpha={props.active || props.bubble ? 1 : 0} />
        {/* Never at 0 alpha, or it would never load and measure itself. */}
        <text
          x={pillX() + (pillWidth() - textWidth()) / 2}
          height={HIT}
          lineHeight={HIT}
          verticalAlign="middle"
          fontSize={type.caption}
          fontWeight={weight.semibold}
          color={color.bg}
          alpha={props.bubble ? 1 : 0.001}
          transition={{ alpha: motion.fast }}
          onEvent={{ loaded: (_node: ElementNode, event: any) => { if (event) setMeasured(event.dimensions.w); } }}
        >
          {props.label}
        </text>
      </view>
    </view>
  );
}
