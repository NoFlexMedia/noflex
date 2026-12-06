// SPDX-License-Identifier: AGPL-3.0-only
//
// A poster or landscape card. Focus does what hover and a press do on the web: the
// card lifts on a spring, so the answer to a key press is immediate.

import { useNavigate } from "@solidjs/router";
import { useHold } from "@solidtv/solid/primitives";
import { createEffect, createMemo, createSignal, on, onCleanup, Show } from "solid-js";
import type { ElementNode, NodeProps } from "@solidtv/solid";
import { titleCase } from "$format";
import { handFocusOn, offer } from "$lib/focus.js";
import { WORK_DETAIL } from "$lib/graphql/documents.js";
import { preload } from "$lib/graphql.js";
import { subtitleFor } from "$lib/playback.js";
import type { Work } from "$lib/types.js";
import { ui } from "$lib/ui.js";
import { pickImage } from "$lib/images.js";
import { latest } from "$lib/indexing.js";
import { flight, hidden, launchOpen, offerCard, rectOf } from "$lib/morph.js";
import { rollIn } from "$lib/motion.js";
import { revealInRow } from "$lib/rows.js";
import { userDataOf } from "$lib/watch.js";
import { color, gradient, motion, radius, toward, type, weight } from "../theme.js";
import Artwork, { artworkSrc } from "$components/Artwork.js";
import Icon from "$components/Icon.js";
import { noteCardFocus, openCardMenu } from "$components/CardMenu.js";

export const POSTER = { width: 240, height: 360, total: 460 } as const;
export const WIDE = { width: 448, height: 252, total: 252 } as const;

// Long enough to not fire on every card a held key passes.
const INTENT_MS = 500;
const RING = 6;
const LIFT = 1.07;
// Held this long, OK opens the card's menu instead of its title.
const HOLD_MS = 600;

/**
 * `place` is where Back finds this card again: its work, unless a grid says by position.
 * `rollout` is its place in the list's rollout as the list first appears, if it has one.
 */
export default function WorkCard(props: NodeProps & { work: Work; wide?: boolean; onChosen?: (work: Work) => void; place?: string; rollout?: number }) {
  const navigate = useNavigate();
  const [focused, setFocused] = createSignal(false);
  // A press sinks the lifted card until the press resolves.
  const [pressed, setPressed] = createSignal(false);
  const size = () => (props.wide ? WIDE : POSTER);
  // A match arriving brings its title and year along with the art.
  const shown = createMemo(() => latest(props.work));
  const data = () => userDataOf(props.work);
  const progress = () => {
    const known = data();
    if (!known || known.played || !known.positionMs || !props.work.runtimeMs) return null;
    return Math.min(1, known.positionMs / props.work.runtimeMs);
  };
  // Where a list asks for the series, an episode leads with it: "Low Water" means nothing alone.
  const heading = () => (shown().kind === "EPISODE" ? shown().seriesTitle ?? shown().title : shown().title);
  const line = () => {
    const work = shown();
    const episodeTitle = work.kind === "EPISODE" && work.seriesTitle && !/^episode \d+$/i.test(work.title) ? work.title : "";
    return [subtitleFor(work), episodeTitle, work.kind !== "EPISODE" ? titleCase(work.kind) : ""].filter(Boolean).join(" · ");
  };

  let node: ElementNode | undefined;
  let intent: ReturnType<typeof setTimeout> | undefined;
  let revealing: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => { clearTimeout(intent); clearTimeout(revealing); });
  const place = () => props.place ?? `work:${props.work.id}`;
  // On a change too: a rail reuses its cards for whatever it shows next, like another season.
  createEffect(on(place, () => { if (node) offer(node); }));
  function onFocusChanged(has: boolean) {
    setFocused(has);
    noteCardFocus(has);
    clearTimeout(intent);
    clearTimeout(revealing);
    if (!has) { setPressed(false); return; }
    // Back from this card's title flies its poster home, to where the card is lifted to.
    // Measured at the lift it's springing to, not where it starts from.
    if (node) offerCard(node, props.work.id, rectOf(node, art(), LIFT));
    revealing = setTimeout(() => { if (node) revealInRow(node); }, 0);
    intent = setTimeout(() => {
      preload(WORK_DETAIL, { id: props.work.id });
      ui.backdrop = pickImage(shown().images, "backdrop");
    }, INTENT_MS);
  }

  const art = () => ({ x: 0, y: 0, width: size().width, height: size().height });
  const openMenu = () => { setPressed(false); if (node) openCardMenu({ work: shown(), title: heading(), subtitle: line(), card: node }); };
  // A tap opens the title as the key comes up, or once the hold time passes on a remote
  // that sends no key-up; held, with the key repeating, it opens the menu, and only that.
  const [holdEnter, releaseEnter] = useHold({
    holdThreshold: HOLD_MS,
    // Where the key-up always comes, still down at the threshold is a hold, however late
    // the system starts repeating: a desktop keyboard can take 660 ms to repeat, past the
    // threshold. Only webOS's OK may never send its key-up, so there a key that hasn't
    // repeated by then is taken for a tap.
    holdRequiresRepeat: __TARGET__ === "webos",
    onEnter: () => {
      setPressed(false);
      if (props.onChosen) { props.onChosen(props.work); return; }
      if (node) launchOpen(node, props.work.id, artworkSrc(shown(), props.wide ? "thumb" : "poster", size().width, size().height), rectOf(node, art()));
      navigate(`/works/${props.work.id}`);
    },
    onHold: openMenu,
  });

  return (
    <view
      {...props}
      ref={(element: ElementNode) => {
        node = element;
        // Not the card a poster is flying back to: it would land on a card half faded in.
        if (props.rollout !== undefined && flight()?.work !== props.work.id) rollIn(element, props.rollout);
      }}
      place={place()}
      onDestroy={handFocusOn}
      width={size().width}
      height={size().total}
      scale={focused() ? (pressed() ? 1.02 : LIFT) : 1}
      zIndex={focused() ? 5 : 1}
      transition={{ scale: motion.spring }}
      onFocusChanged={onFocusChanged}
      // useHold reads the event's `repeat`: every argument goes through.
      onEnter={(...args: Parameters<typeof holdEnter>) => { if (!args[0]?.repeat) setPressed(true); return holdEnter(...args); }}
      onEnterRelease={(...args: Parameters<typeof releaseEnter>) => { setPressed(false); return releaseEnter(...args); }}
      onMenu={() => { openMenu(); return true; }}
    >
      {/* Hidden while its poster is in flight (lib/morph.ts), never quite 0, or it'd never load. */}
      <Artwork work={shown()} kind={props.wide ? "thumb" : "poster"} width={size().width} height={size().height} alpha={hidden(props.work.id, "card", node) ? 0.001 : 1} />
      <view
        x={-RING}
        y={-RING}
        width={size().width + RING * 2}
        height={size().height + RING * 2}
        color={color.clear}
        borderRadius={radius.m + RING}
        border={{ width: 4, color: color.focus }}
        alpha={focused() ? 1 : 0}
        transition={{ alpha: motion.fast }}
      />
      <Show when={data()?.played}>
        <view x={12} y={12} width={40} height={40} borderRadius={20} color={color.accent}>
          <Icon name="check" size={24} x={8} y={8} color={color.accentInk} />
        </view>
      </Show>
      <Show when={progress() != null}>
        <view x={14} y={size().height - 20} width={size().width - 28} height={6} borderRadius={3} color={0xffffff38}>
          <view width={(size().width - 28) * (progress() ?? 0)} height={6} borderRadius={3} color={color.accent} />
        </view>
      </Show>
      <Show when={props.wide} fallback={
        <>
          <text y={size().height + 16} width={size().width} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={focused() ? color.text : color.text2}>{heading()}</text>
          <text y={size().height + 50} width={size().width} contain="width" maxLines={1} fontSize={22} color={color.text3}>{line()}</text>
        </>
      }>
        <view y={size().height - 110} width={size().width} height={110} borderRadius={[0, 0, radius.m, radius.m]} linearGradient={gradient([0x00000000, 0x000000d9], toward.down)} />
        <text x={18} y={size().height - 88} width={size().width - 36} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold}>{heading()}</text>
        <text x={18} y={size().height - 54} width={size().width - 36} contain="width" maxLines={1} fontSize={22} color={color.text2}>{line()}</text>
      </Show>
    </view>
  );
}
