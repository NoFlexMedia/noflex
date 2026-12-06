// SPDX-License-Identifier: AGPL-3.0-only
//
// A card's menu: what the title's page offers, without opening it. A remote has no
// hover and no right click, so holding OK on a card opens it, as does a remote's own
// menu or info key. Shell draws it over the page, and focus goes back to the card.

import { useNavigate } from "@solidjs/router";
import type { ElementNode } from "@solidtv/solid";
import { createEffect, createSignal, on, onCleanup, Show } from "solid-js";
import { canMarkUnwatched, canSmartMark, editionLabel, episodesOf, favoriteLabel, fileLabel, loadSmartMarks, markWatched, NO_MARKS, offersResume, pickUpNext, playLabel, RESTART_LABEL, resumeMsOf, setFavorite, SMART_HERE_LABEL, SMART_MARK_LABEL, toggleSmartMark, UNWATCHED_LABEL, upNextLabel, versionsOf, WATCHED_LABEL, type SmartMarks, type UpNext } from "$lib/actions.js";
import { isPlayable, playWork } from "$lib/playback.js";
import { changeSetting, settings } from "$lib/settings.js";
import type { Work } from "$lib/types.js";
import { attempt, toast } from "$lib/ui.js";
import { userDataOf } from "$lib/watch.js";
import { color, GUTTER, SCREEN, weight } from "../theme.js";
import Sheet, { type SheetChoice } from "$components/Sheet.js";

/** What the card says of itself, for the menu's header, and the card to give focus back to. */
interface Opened { work: Work; title: string; subtitle: string; card: ElementNode }

const [opened, setOpened] = createSignal<Opened | null>(null);
const [onCard, setOnCard] = createSignal(false);

export function openCardMenu(menu: Opened): void {
  setOpened(menu);
  if (!settings.cardMenuKnown) changeSetting("cardMenuKnown", true);
}

let leaving: ReturnType<typeof setTimeout> | undefined;
/** A card took focus or lost it. From one card to the next counts as staying. */
export function noteCardFocus(has: boolean): void {
  clearTimeout(leaving);
  if (has) setOnCard(true);
  else leaving = setTimeout(() => setOnCard(false), 0);
}

// Long enough that browsing past cards doesn't flash it.
const HINT_AFTER_MS = 1500;
const HINT = "Hold OK for more";

function Hint() {
  const [shown, setShown] = createSignal(false);
  const [measured, setMeasured] = createSignal(0);
  createEffect(on(onCard, (has) => {
    setShown(false);
    if (!has) return;
    const timer = setTimeout(() => setShown(true), HINT_AFTER_MS);
    onCleanup(() => clearTimeout(timer));
  }));
  const width = () => (measured() || 200) + 48;
  return (
    <Show when={shown() && !settings.cardMenuKnown && !opened()}>
      <view x={SCREEN.width - GUTTER - width()} y={SCREEN.height - 104} width={width()} height={48} zIndex={140} borderRadius={24} color={0x16181ee6} border={{ width: 2, color: color.lineStrong }} skipFocus>
        <text x={24} height={48} lineHeight={48} fontSize={22} fontWeight={weight.semibold} color={color.text2} onEvent={{ loaded: (_node: ElementNode, event: any) => { if (event) setMeasured(event.dimensions.w); } }}>{HINT}</text>
      </view>
    </Show>
  );
}

function Menu(props: Opened) {
  const navigate = useNavigate();
  const work = props.work;
  const known = () => userDataOf(work);
  const playable = isPlayable(work);
  const episodic = work.kind === "SERIES" || work.kind === "SEASON";
  const resumeMs = () => resumeMsOf(known());

  // Worked out as the menu opens, never for a card that's only shown: Play on a series is its next episode.
  const [upNext, setUpNext] = createSignal<UpNext | null>(null);
  const nextReady = episodic ? episodesOf(work).then(pickUpNext) : Promise.resolve(null);
  nextReady.then(setUpNext, () => {});
  const [marks, setMarks] = createSignal<SmartMarks>(NO_MARKS);
  const marksReady = canSmartMark(work) ? loadSmartMarks(work.id).catch(() => NO_MARKS) : Promise.resolve(NO_MARKS);
  void marksReady.then(setMarks);

  const [page, setPage] = createSignal<"actions" | "versions">("actions");
  const [row, setRow] = createSignal("play");
  const [versions, setVersions] = createSignal<SheetChoice[]>([]);
  let loadingVersions = false;

  const close = () => setOpened(null);
  const choices = (): SheetChoice[] => {
    const now = known();
    const list: SheetChoice[] = [];
    if (playable) {
      list.push({ value: "play", label: playLabel(resumeMs()) });
      if (offersResume(resumeMs())) list.push({ value: "restart", label: RESTART_LABEL });
      list.push({ value: "versions", label: "Play version…", more: true });
    } else if (episodic) {
      list.push({ value: "play", label: upNext() ? upNextLabel(upNext()!) : "Play" });
    }
    if (!now?.played) list.push({ value: "watched", label: WATCHED_LABEL });
    if (canMarkUnwatched(now)) list.push({ value: "unwatched", label: UNWATCHED_LABEL, hint: now?.played ? undefined : "Forgets where you stopped" });
    list.push({ value: "favorite", label: favoriteLabel(now) });
    if (canSmartMark(work)) {
      list.push({ value: "smart", label: SMART_MARK_LABEL, hint: marks().device ? `For your devices: ${marks().deviceState}` : undefined, on: marks().device });
      list.push({ value: "smart-here", label: SMART_HERE_LABEL, hint: marks().here ? `For this TV: ${marks().hereState}` : undefined, on: marks().here });
    }
    // Up from an episode or a season: an episode in a season has a parent that isn't its show.
    if (work.kind === "EPISODE" && work.parentId && work.parentId !== work.seriesId) list.push({ value: "season", label: "Go to season" });
    if ((work.kind === "EPISODE" || work.kind === "SEASON") && work.seriesId) list.push({ value: "show", label: "Go to show" });
    list.push({ value: "title", label: "Go to title" });
    // A tick only where a choice is on, not on whichever row was picked last.
    return list.map((choice) => ({ ...choice, on: choice.on ?? false }));
  };

  const openVersions = () => {
    if (loadingVersions) return;
    loadingVersions = true;
    void attempt(async () => {
      const found = await versionsOf(work);
      const several = found.length > 1;
      const list = found.reduce((all, { edition, files }) => all.concat(files.map((file) => ({
        value: `${edition.id} ${file.id}`,
        label: several ? editionLabel(edition) : fileLabel(file),
        hint: several ? fileLabel(file) : undefined,
      }))), [] as SheetChoice[]);
      if (!list.length) throw new Error(`“${work.title}” has nothing playable attached yet.`);
      setVersions(list);
      setPage("versions");
    }).finally(() => { loadingVersions = false; });
  };

  const pick = (value: string) => {
    setRow(value);
    switch (value) {
      case "versions": openVersions(); return;
      case "play":
        close();
        if (playable) void playWork(work);
        else void nextReady.then((next) => { if (next) void playWork(next.work); else toast(`“${work.title}” has nothing to play yet.`); }, () => toast(`“${work.title}” is out of reach.`, "error"));
        return;
      case "restart": close(); void playWork(work, { fromStart: true }); return;
      case "watched": close(); void markWatched(work, true).then((done) => { if (done) toast("Marked as watched", "success"); }); return;
      case "unwatched": close(); void markWatched(work, false).then((done) => { if (done) toast("Marked as unwatched", "success"); }); return;
      case "favorite": {
        const favorite = !known()?.favorite;
        close();
        void setFavorite(work, favorite).then((done) => { if (done) toast(favorite ? "Added to favorites" : "Removed from favorites", "success"); });
        return;
      }
      case "smart":
      case "smart-here":
        close();
        void marksReady.then((now) => toggleSmartMark(work.id, value === "smart-here", now));
        return;
      case "title": close(); navigate(`/works/${work.id}`); return;
      case "season": close(); navigate(`/works/${work.parentId}`); return;
      case "show": close(); navigate(`/works/${work.seriesId}`); return;
    }
  };

  const pickVersion = (value: string) => {
    const [editionId, mediaFileId] = value.split(" ");
    close();
    void playWork(work, { editionId, mediaFileId });
  };

  return (
    <Show when={page() === "versions"} fallback={
      <Sheet title={props.title} subtitle={props.subtitle} choices={choices()} value={row()} returnTo={props.card} onPick={pick} onClose={close} />
    }>
      <Sheet title="Play version" subtitle={props.title} choices={versions()} value="" returnTo={props.card} onPick={pickVersion} onClose={() => setPage("actions")} />
    </Show>
  );
}

/** Shell's: the menu of whichever card asked, and the hint that says how. */
export default function CardMenu() {
  return (
    <>
      <Hint />
      <Show when={opened()} keyed>{(menu) => <Menu {...menu} />}</Show>
    </>
  );
}
