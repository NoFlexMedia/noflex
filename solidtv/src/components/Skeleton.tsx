// SPDX-License-Identifier: AGPL-3.0-only
//
// Holds the content's shape while it loads: each is the real layout's geometry, so
// nothing jumps as it fills in. No shimmer: a moving highlight keeps the renderer
// drawing, and pages here paint from cache often enough not to need it.

import { For } from "solid-js";
import { color, GUTTER, PAGE_WIDTH, PAGE_X, radius, SCREEN } from "../theme.js";
import { POSTER, WIDE } from "$components/WorkCard.js";

const fill = color.surface2;
const CARD_GAP = 32;
const range = (count: number) => Array.from({ length: count }, (_, index) => index);

/** A card's caption: its title and its line, as `WorkCard` sets them under a poster. */
function Caption(props: { y: number; width: number }) {
  return (
    <>
      <view y={props.y + 20} width={props.width * 0.72} height={24} borderRadius={radius.xs} color={fill} />
      <view y={props.y + 56} width={props.width * 0.45} height={18} borderRadius={radius.xs} color={fill} />
    </>
  );
}

/** A rail: its heading, then a row of cards at the rail's size, posters or wide ones. */
export default function Skeleton(props: { y?: number; wide?: boolean }) {
  const card = props.wide ? WIDE : POSTER;
  const count = Math.ceil((SCREEN.width - PAGE_X - GUTTER) / (card.width + CARD_GAP));
  return (
    <view y={props.y ?? 120} skipFocus>
      <view width={320} height={36} borderRadius={radius.s} color={fill} />
      <For each={range(count)}>
        {(index) => (
          <view x={index * (card.width + CARD_GAP)} y={72}>
            <view width={card.width} height={card.height} borderRadius={radius.m} color={fill} />
            {/* A wide card's title is drawn on its picture; a poster's sits under it. */}
            {props.wide ? null : <Caption y={card.height} width={card.width} />}
          </view>
        )}
      </For>
    </view>
  );
}

/** A rail's shape, sized to stand in a `Column` where the rail will be. */
export function RailSkeleton(props: { height: number; wide?: boolean; y?: number }) {
  return (
    <view width={SCREEN.width - PAGE_X} height={props.height} skipFocus>
      <Skeleton y={props.y ?? 0} wide={props.wide} />
    </view>
  );
}

/** A grid of cards (`WorkGrid`, Live TV's channels): `rows` of `columns`, at the grid's own sizes. */
export function GridSkeleton(props: { columns: number; card?: { width: number; height: number }; gap?: number; rows?: number; captions?: boolean; y?: number }) {
  const card = () => props.card ?? POSTER;
  const gap = () => props.gap ?? 36;
  const pitch = () => card().height + (props.captions === false ? 0 : POSTER.total - POSTER.height) + gap();
  return (
    <view y={props.y ?? 0} skipFocus>
      <For each={range((props.rows ?? 2) * props.columns)}>
        {(index) => (
          <view x={(index % props.columns) * (card().width + gap())} y={Math.floor(index / props.columns) * pitch()}>
            <view width={card().width} height={card().height} borderRadius={radius.m} color={fill} />
            {props.captions === false ? null : <Caption y={card().height} width={card().width} />}
          </view>
        )}
      </For>
    </view>
  );
}

/** The bars of a hero's text and the row of buttons under it, bottom-aligned at `bottom`. */
function HeroText(props: { x: number; bottom: number; width: number }) {
  return (
    <view x={props.x} skipFocus>
      <view y={props.bottom - 300} width={180} height={22} borderRadius={radius.xs} color={fill} />
      <view y={props.bottom - 256} width={props.width * 0.55} height={72} borderRadius={radius.s} color={fill} />
      <view y={props.bottom - 162} width={props.width * 0.3} height={28} borderRadius={radius.xs} color={fill} />
      <For each={[0, 1]}>{(line) => <view y={props.bottom - 110 + line * 42} width={props.width * (line ? 0.62 : 0.8)} height={26} borderRadius={radius.xs} color={fill} />}</For>
    </view>
  );
}

/** Buttons as `Title` and Home lay them out: the primary, then a few round ones. */
function ButtonRow(props: { x: number; y: number }) {
  return (
    <view x={props.x} y={props.y} skipFocus>
      <view width={280} height={80} borderRadius={40} color={fill} />
      <For each={range(4)}>{(index) => <view x={298 + index * 98} width={80} height={80} borderRadius={40} color={fill} />}</For>
    </view>
  );
}

/** Home's hero over its first rails. */
export function HomeSkeleton(props: { heroHeight: number; textBottom: number; buttonsY: number }) {
  return (
    <view skipFocus>
      <HeroText x={0} bottom={props.textBottom} width={1200} />
      <ButtonRow x={0} y={props.buttonsY} />
      <Skeleton y={props.heroHeight + 8} wide />
    </view>
  );
}

/** A title page: its poster, the text beside it, its buttons, then the first rail. */
export function TitleSkeleton(props: { top: number; poster: { width: number; height: number }; infoX: number; buttonsY: number; heroHeight: number }) {
  return (
    <view skipFocus>
      <view y={props.top} width={props.poster.width} height={props.poster.height} borderRadius={radius.m} color={fill} />
      <HeroText x={props.infoX} bottom={props.top + props.poster.height} width={PAGE_WIDTH - props.infoX - 64} />
      <ButtonRow x={props.infoX} y={props.buttonsY} />
      <Skeleton y={props.heroHeight + 8} />
    </view>
  );
}
