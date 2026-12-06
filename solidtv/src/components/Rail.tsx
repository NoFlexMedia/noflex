// SPDX-License-Identifier: AGPL-3.0-only

import { Row } from "@solidtv/solid/primitives";
import { Index } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
import { handFocusOn } from "$lib/focus.js";
import type { Work } from "$lib/types.js";
import { GUTTER, PAGE_WIDTH, type, weight } from "../theme.js";
import WorkCard, { POSTER, WIDE } from "$components/WorkCard.js";

const HEADING = 72;
export const railHeight = (wide?: boolean) => HEADING + (wide ? WIDE.total : POSTER.total) + 48;

export default function Rail(props: NodeProps & { title: string; items: Work[]; wide?: boolean; onChosen?: (work: Work) => void }) {
  return (
    <view {...props} width={PAGE_WIDTH} height={railHeight(props.wide)} forwardFocus={1} onDestroy={handFocusOn}>
      <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>{props.title}</text>
      <Row y={HEADING} width={PAGE_WIDTH - GUTTER} height={props.wide ? WIDE.total : POSTER.total} gap={32} scroll="auto">
        {/* Index, not For: a refetch hands over new objects, and For would rebuild the card holding focus. */}
        {/* The web's rollout: each card as the rail first appears; a refetch keeps its cards. */}
        <Index each={props.items}>{(work, index) => <WorkCard work={work()} wide={props.wide} onChosen={props.onChosen} rollout={index} />}</Index>
      </Row>
    </view>
  );
}
