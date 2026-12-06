// SPDX-License-Identifier: AGPL-3.0-only
//
// The web's toast motion (Toaster.svelte): it rises in on the spring, and drifts out,
// holding what it said while it goes.

import { createEffect, createSignal, on, Show } from "solid-js";
import type { ElementNode } from "@solidtv/solid";
import { enter, leave } from "$lib/motion.js";
import { ui } from "$lib/ui.js";
import { color, ease, radius, SCREEN, type, weight } from "../theme.js";
import Icon from "$components/Icon.js";

const WIDTH = 840;
const IN = { duration: 380, easing: ease.spring };
const OUT = { duration: 180, easing: ease.out };

export default function Toaster() {
  // What's on screen: the toast, or the last one while it leaves.
  const [shown, setShown] = createSignal(ui.toast);
  let card: ElementNode | undefined;
  createEffect(on(() => ui.toast, (next) => {
    if (next) { setShown(next); return; }
    const going = shown();
    void leave(card, { alpha: 0, dy: 10 }, OUT).then(() => { if (!ui.toast && shown() === going) setShown(null); });
  }, { defer: true }));
  const icon = () => (shown()?.kind === "error" ? "warning-circle" : shown()?.kind === "success" ? "check-circle" : "info");
  const tint = () => (shown()?.kind === "error" ? color.danger : shown()?.kind === "success" ? color.success : color.text2);
  return (
    // Keyed: each toast comes in afresh, as the web's do.
    <Show when={shown()} keyed>
      {(toast) => (
        <view ref={(node: ElementNode) => { card = node; enter(node, { alpha: 0, dy: 24 }, IN); }} x={SCREEN.width - WIDTH - 64} y={56} width={WIDTH} height={108} zIndex={200} color={0x16181eff} borderRadius={radius.l} border={{ width: 2, color: color.lineStrong }} skipFocus>
          <Icon name={icon()} size={40} x={32} y={34} color={tint()} />
          <text x={92} y={12} width={WIDTH - 124} height={84} contain="both" verticalAlign="middle" maxLines={2} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold}>{toast.message}</text>
        </view>
      )}
    </Show>
  );
}
