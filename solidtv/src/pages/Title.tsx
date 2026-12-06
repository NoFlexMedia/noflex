// SPDX-License-Identifier: AGPL-3.0-only
//
// A title's page: what it is, how to play it, and what's inside it. Everything an
// administrator would change about it stays in the web client.

import { useNavigate, useParams } from "@solidjs/router";
import { Column, Row } from "@solidtv/solid/primitives";
import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from "solid-js";
import { hasFocus, type ElementNode, type NodeProps } from "@solidtv/solid";
import { audioFormat, codecName, dynamicRange, levelName, probedCodec, profileName, runtime, techBadges, titleCase } from "$format";
import { canMarkUnwatched, canSmartMark, editionLabel, favoriteLabel, fileLabel, loadSmartMarks, markedEpisodes, markWatched, NO_MARKS, offersResume, pickUpNext, playLabel, RESTART_LABEL, resumeMsOf, setFavorite, smartMarkTip, toggleSmartMark, UNWATCHED_LABEL, upNextLabel, WATCHED_LABEL, type SmartMarks, type UpNext } from "$lib/actions.js";
import { sought } from "$lib/focus.js";
import { bytes } from "$lib/format.js";
import { MEDIA_FILES, WORK_CRUMB, WORK_DETAIL } from "$lib/graphql/documents.js";
import { createQuery } from "$lib/graphql.js";
import { latest } from "$lib/indexing.js";
import { pickImage, sized } from "$lib/images.js";
import type { ClientCapabilities } from "$codecs";
import { fetchChildren, isPlayable, playableHere, player, playWork, subtitleFor } from "$lib/playback.js";
import { arriving, hidden, offerTitle, rectOf } from "$lib/morph.js";
import { fadeIn } from "$lib/motion.js";
import { revealInRow } from "$lib/rows.js";
import { app } from "$lib/session.js";
import { mediaUrl } from "$lib/tokens.js";
import { audioChoices, preferredAudio, preferredSubtitle, subtitleChoices } from "$tracks";
import type { Work } from "$lib/types.js";
import { ui } from "$lib/ui.js";
import { chapterStops } from "$player";
import { setUserData, userDataOf } from "$lib/watch.js";
import { color, duration, ease, motion, PAGE_WIDTH, PAGE_X, radius, SCREEN, type, weight } from "../theme.js";
import Icon from "$components/Icon.js";
import Button, { labelWidth } from "$components/Button.js";
import ChapterRail, { CHAPTER_HEIGHT } from "$components/player/ChapterRail.js";
import Rail, { railHeight } from "$components/Rail.js";
import Sheet from "$components/Sheet.js";
import { RailSkeleton, TitleSkeleton } from "$components/Skeleton.js";
import State from "$components/State.js";
import Artwork, { artworkSrc } from "$components/Artwork.js";

const HERO_HEIGHT = 760;
const POSTER_WIDTH = 340;
/** The hero's art and text block: a poster's height, from its top. */
const HERO_TOP = 72;
const HERO_ART = 510;
const HERO_BUTTONS_Y = 596;
const INFO_X = POSTER_WIDTH + 60;
const INFO_WIDTH = PAGE_WIDTH - INFO_X - 64;
const PROGRESS_WIDTH = 220;
const FACE = 150;
const CARD = 230;
const CAST_HEIGHT = FACE + 90;
const SECTION_HEAD = 72;
const FACT_ROW = 88;
// Room inside Technical details for its focus ring, which would sit off screen above it once scrolled to.
const RING_INSET = 20;
const FACT_WIDTH = (PAGE_WIDTH - 64) / 3;
const FACE_TINTS = [0x5a688cff, 0x7a5a8cff, 0x5a8c7aff, 0x8c7a5aff, 0x8c5a68ff, 0x5a7a8cff];
const CREW_ROLES = ["Director", "Writer", "Producer", "Composer"];

const initials = (name: string) => name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part.charAt(0)).join("").toUpperCase();
const tintOf = (name: string) => FACE_TINTS[name.split("").reduce((sum, char) => sum + char.charCodeAt(0), 0) % FACE_TINTS.length];

function Badge(props: { label: string }) {
  return (
    <view width={labelWidth(props.label, 20) + 24} height={34} borderRadius={radius.xs} color={color.clear} border={{ width: 2, color: color.lineStrong }}>
      <text width={labelWidth(props.label, 20) + 24} height={34} lineHeight={34} contain="both" textAlign="center" fontSize={20} fontWeight={weight.semibold} color={color.text2}>{props.label}</text>
    </view>
  );
}

function CastCard(props: NodeProps & { name: string; detail?: string; photo?: string | null }) {
  const [focused, setFocused] = createSignal(false);
  const [loaded, setLoaded] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  // A headshot is a portrait: made square from its top, it keeps the head.
  const src = () => (props.photo && !failed() ? sized(mediaUrl(props.photo), FACE, FACE, "top") : null);
  let node: ElementNode | undefined;
  let revealing: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(revealing));
  return (
    <view
      {...props}
      ref={(element: ElementNode) => { node = element; }}
      width={CARD}
      height={CAST_HEIGHT}
      scale={focused() ? 1.06 : 1}
      zIndex={focused() ? 5 : 1}
      transition={{ scale: motion.spring }}
      onFocusChanged={(has: boolean) => {
        setFocused(has);
        clearTimeout(revealing);
        if (has) revealing = setTimeout(() => { if (node) revealInRow(node); }, 0);
      }}
    >
      <view x={(CARD - FACE) / 2} width={FACE} height={FACE} borderRadius={FACE / 2} color={tintOf(props.name)}>
        {/* Text draws over every quad, so the initials go once the photo is in. */}
        <Show when={!src() || !loaded()}>
          <text width={FACE} height={FACE} lineHeight={FACE} contain="both" textAlign="center" fontSize={type.title} fontWeight={weight.bold}>{initials(props.name)}</text>
        </Show>
        <Show when={src()}>
          {(url) => (
            <view
              src={url()}
              width={FACE}
              height={FACE}
              borderRadius={FACE / 2}
              // The renderer only loads what it would draw, so this can't start at 0.
              alpha={loaded() ? 1 : 0.001}
              transition={{ alpha: { duration: duration.slow, easing: ease.out } }}
              onEvent={{ loaded: () => setLoaded(true), failed: () => setFailed(true) }}
            />
          )}
        </Show>
        <view width={FACE} height={FACE} borderRadius={FACE / 2} color={color.clear} border={{ width: 4, color: focused() ? color.focus : color.clear }} />
      </view>
      <text y={FACE + 14} width={CARD} contain="width" maxLines={1} textAlign="center" fontSize={type.caption} fontWeight={weight.semibold} color={focused() ? color.text : color.text2}>{props.name}</text>
      <Show when={props.detail}>
        <text y={FACE + 48} width={CARD} contain="width" maxLines={1} textAlign="center" fontSize={21} color={color.text3}>{props.detail}</text>
      </Show>
    </view>
  );
}
type SheetKind = "version" | "edition" | "audio" | "subtitle";

/**
 * The season picked on each series' page this session, so Back from one of its episodes
 * (or anywhere) opens on it rather than on the first. Remembered as the viewer goes, not
 * worked out from where they came back from.
 */
const pickedSeason = new Map<string, string>();

/** Kinds whose page lists what's under them (`Children`). */
const hasChildren = (work: Work) => ["SERIES", "SEASON", "ARTIST", "ALBUM"].includes(work.kind);

/**
 * The space `Children` will take, held while it loads, so what's below moves once if
 * at all: a series' seasons and its first season's episodes, a season's episodes, an
 * artist's albums, an album's tracks.
 */
function ChildrenSkeleton(props: { kind: string }) {
  return (
    <>
      <Show when={props.kind === "SERIES" || props.kind === "ARTIST"}>
        <RailSkeleton height={railHeight()} />
      </Show>
      <Show when={props.kind === "SERIES" || props.kind === "SEASON" || props.kind === "ALBUM"}>
        <RailSkeleton height={railHeight(true)} wide />
      </Show>
    </>
  );
}

function Children(props: {
  work: Work;
  /** Counts marks that took episodes with them, or changed one (`markedEpisodes`), wherever they were made. */
  marked: number;
  onUpNext: (next: UpNext | null) => void;
}) {
  const navigate = useNavigate();
  const [top, setTop] = createSignal<Work[]>([]);
  // Until the first answer, a rail's shape holds the space the first rail will take.
  const [arrived, setArrived] = createSignal(false);
  const [seasonId, setSeasonId] = createSignal<string | null>(null);
  const [episodes, setEpisodes] = createSignal<Work[]>([]);
  // The season whose episodes are on screen, so a season still loading holds their space.
  const [episodesOf, setEpisodesOf] = createSignal<string | null>(null);

  // Rereads after a mark: the server marked each episode, which overrides set
  // before it (a finished episode, say) would hide.
  const reread = (list: Work[]) => { if (props.marked) for (const item of list) if (item.userData) setUserData(item.id, item.userData); };

  createEffect(on(() => [props.work.id, props.marked] as const, ([, marked]) => {
    let stale = false;
    onCleanup(() => { stale = true; });
    (async () => {
      const children = await fetchChildren(props.work.libraryId, props.work.id);
      if (stale) return;
      reread(children);
      setTop(children);
      setArrived(true);
      const seasons = children.filter((child) => child.kind === "SEASON");
      const picked = pickedSeason.get(props.work.id);
      if (!marked || !seasons.some((season) => season.id === seasonId())) setSeasonId(seasons.some((season) => season.id === picked) ? picked! : seasons[0]?.id ?? null);
      if (props.work.kind !== "SERIES" && props.work.kind !== "SEASON") return;
      // The episode to start from: in progress first, then the first unwatched, else the very first.
      const groups = seasons.length ? await Promise.all(seasons.map((season) => fetchChildren(props.work.libraryId, season.id))) : [children];
      if (stale) return;
      const all = groups.reduce((sum, group) => sum.concat(group), [] as Work[]);
      reread(all);
      // Back from an episode returns to it, in its own season.
      const back = sought();
      const from = seasons.length && back ? groups.findIndex((group) => group.some((item) => `work:${item.id}` === back)) : -1;
      // The episode Back is returning to wins over the season picked last.
      if (from >= 0) { setSeasonId(seasons[from]!.id); pickedSeason.set(props.work.id, seasons[from]!.id); }
      props.onUpNext(pickUpNext(all));
    })().catch(() => {});
  }));

  createEffect(on(() => [seasonId(), props.marked] as const, ([id]) => {
    if (!id) { setEpisodes([]); return; }
    let stale = false;
    onCleanup(() => { stale = true; });
    fetchChildren(props.work.libraryId, id).then((list) => { if (!stale) batch(() => { reread(list); setEpisodes(list); setEpisodesOf(id); }); }).catch(() => {});
  }));

  const seasons = () => top().filter((child) => child.kind === "SEASON");
  const flat = () => top().filter((child) => child.kind !== "SEASON");
  const flatIsEpisodes = () => flat().some((child) => child.kind === "EPISODE" || child.kind === "TRACK");
  const flatTitle = () => (props.work.kind === "ARTIST" ? "Albums" : props.work.kind === "ALBUM" ? "Tracks" : "Episodes");
  const pickSeason = (season: Work) => {
    if (season.id === seasonId()) navigate(`/works/${season.id}`);
    else { setSeasonId(season.id); pickedSeason.set(props.work.id, season.id); }
  };

  return (
    <>
      <Show when={!arrived()}>
        <ChildrenSkeleton kind={props.work.kind} />
      </Show>
      <Show when={seasons().length}>
        <Rail title="Seasons" items={seasons()} height={railHeight()} onChosen={pickSeason} />
      </Show>
      {/* A season is marked from its card's menu (hold OK), like any title. */}
      <Show when={arrived() && seasonId() && episodesOf() === null}>
        <RailSkeleton height={railHeight(true)} wide />
      </Show>
      {/* Keyed by season: another season's episodes roll out afresh, as on the web. */}
      <Show when={episodes().length ? episodesOf() : null} keyed>
        {(_season: string) => <Rail title={seasons().find((season) => season.id === seasonId())?.title ?? "Episodes"} items={episodes()} wide height={railHeight(true)} />}
      </Show>
      <Show when={flat().length}>
        <Rail title={flatTitle()} items={flat()} wide={flatIsEpisodes()} height={railHeight(flatIsEpisodes())} />
      </Show>
    </>
  );
}

export default function Title() {
  const params = useParams();
  const navigate = useNavigate();
  const detail = createQuery(WORK_DETAIL, () => (params.id ? { id: params.id } : null));
  const work = () => detail.data()?.work;
  const editions = () => detail.data()?.editions ?? [];

  const [editionId, setEditionId] = createSignal<string | null>(null);
  createEffect(() => { if (!editions().some((edition) => edition.id === editionId())) setEditionId(editions()[0]?.id ?? null); });
  const edition = () => editions().find((item) => item.id === editionId());

  // Versions come best for this TV first, so the one shown chosen is the one it plays best.
  // Undefined while this TV is still being asked; null when it couldn't say, and the server's order stands.
  const [here, setHere] = createSignal<ClientCapabilities | null | undefined>(undefined);
  void playableHere().then((capabilities) => setHere(capabilities), () => setHere(null));
  const media = createQuery(MEDIA_FILES, () => {
    const edition = editionId();
    const capabilities = here();
    return edition && capabilities !== undefined ? { edition, bestFor: capabilities } : null;
  });
  const files = () => media.data()?.mediaFiles ?? [];
  const [mediaId, setMediaId] = createSignal<string | null>(null);
  createEffect(() => { if (!files().some((file) => file.id === mediaId())) setMediaId(files()[0]?.id ?? null); });
  const file = () => files().find((item) => item.id === mediaId());

  const audioStreams = () => file()?.probe?.audio ?? [];
  const subtitleTracks = () => file()?.subtitleTracks ?? [];
  const [audio, setAudio] = createSignal<number | null>(null);
  const [subtitle, setSubtitle] = createSignal<number | null>(null);
  createEffect(on(mediaId, () => {
    setAudio(preferredAudio(audioStreams(), app.playbackPrefs));
    setSubtitle(preferredSubtitle(subtitleTracks(), app.playbackPrefs));
  }));

  const [upNext, setUpNext] = createSignal<UpNext | null>(null);
  createEffect(on(() => params.id, () => setUpNext(null)));
  const [sheet, setSheet] = createSignal<SheetKind | null>(null);

  // A season or episode without art of its own wears its series'.
  // A match brings cast and tags as well as the card's fields.
  let wasIndexing = false;
  createEffect(() => {
    const current = work();
    const indexing = !!(current && latest(current).indexing);
    if (wasIndexing && !indexing) void detail.refetch();
    wasIndexing = indexing;
  });
  const parent = createQuery(WORK_CRUMB, () => {
    const id = work()?.parentId;
    return id ? { id } : null;
  });
  // An episode is in a season when its parent isn't its show (Work.seriesId).
  const seasonOf = () => { const current = work(); return current?.kind === "EPISODE" && current.parentId && current.parentId !== current.seriesId ? current.parentId : null; };
  const showOf = () => { const current = work(); return (current?.kind === "EPISODE" || current?.kind === "SEASON") ? current.seriesId ?? null : null; };
  const heroArt = () => pickImage(work()?.images, "backdrop") ?? pickImage(parent.data()?.work?.images, "backdrop");
  createEffect(() => { ui.backdrop = heroArt(); });
  onMount(() => { ui.backdropDim = true; });
  onCleanup(() => { ui.backdropDim = false; });

  // The poster a card's flight lands on, and Back's leaves from (`lib/morph.ts`).
  let poster: ElementNode | undefined;
  const [posterDrawn, setPosterDrawn] = createSignal(false);
  const posterKind = () => (work()?.kind === "EPISODE" ? "thumb" : "poster");
  // An episode's still is short: it stands on the same line as the text beside it, as a poster does.
  const posterHeight = () => (work()?.kind === "EPISODE" ? 191 : HERO_ART);
  // On the id itself: the cache hands over a new work whenever anything about it changes.
  const workId = createMemo(() => work()?.id);
  createEffect(on(workId, (id) => {
    setPosterDrawn(false);
    if (!id) return;
    // Once laid out: it's placed a frame after it's created.
    let release: (() => void) | undefined;
    const timer = setTimeout(() => {
      const current = work();
      if (!current || current.id !== id) return;
      release = offerTitle(
        id,
        () => (poster ? rectOf(poster) : null),
        () => artworkSrc(current, posterKind(), POSTER_WIDTH, posterHeight()),
        posterDrawn,
      );
    }, 32);
    onCleanup(() => { clearTimeout(timer); release?.(); });
  }));

  const known = createMemo(() => (work() ? userDataOf(work()!) : null));
  const resumeMs = () => resumeMsOf(known());
  const canPlay = () => isPlayable(work());
  const genres = () => work()?.tags?.filter((tag) => tag.namespace === "genre").map((tag) => tag.display).slice(0, 4) ?? [];
  const parental = () => work()?.tags?.find((tag) => tag.namespace === "parental")?.display;
  const metaParts = () => [subtitleFor(work()) !== String(work()?.year) ? subtitleFor(work()) : "", work()?.year, runtime(edition()?.runtimeMs ?? work()?.runtimeMs), parental()].filter(Boolean).join("  ·  ");
  const chosenAudio = () => audioStreams()[audio() ?? 0];
  const badges = () => (canPlay() ? techBadges(file()?.probe, chosenAudio()) : []);
  const credits = () => work()?.credits ?? [];
  const crew = () => CREW_ROLES.map((role) => [role, credits().filter((credit) => credit.role === role).map((credit) => credit.name).join(", ")] as const).filter(([, names]) => names);
  const castCards = () => credits().slice(0, 30);
  const resumePercent = () => {
    const length = edition()?.runtimeMs ?? work()?.runtimeMs ?? 0;
    return length ? Math.min(1, resumeMs() / length) : 0;
  };
  const stops = () => {
    const current = edition();
    const chapters = current?.trickplay?.chapterCues?.length ? current.trickplay.chapterCues : current?.chapters;
    return chapters?.length ? chapterStops(chapters, !!current?.trickplay?.sheets?.length, current?.runtimeMs) : [];
  };
  const facts = () => {
    const video = file()?.probe?.video;
    if (!video) return [];
    const fps = video.frame_rate ? ` @ ${Number(video.frame_rate).toFixed(3).replace(/\.?0+$/, "")} fps` : "";
    const rows: [string, string | null | undefined][] = [
      ["Video", [codecName(probedCodec(video)), profileName(video.profile), levelName(video.codec, video.level)].filter(Boolean).join(" · ")],
      ["Resolution", video.width && video.height ? `${video.width} × ${video.height}${fps}` : null],
      ["Dynamic range", dynamicRange(video) || "SDR"],
      ["Bit depth", video.bit_depth ? `${video.bit_depth}-bit${video.pixel_format ? ` · ${String(video.pixel_format).toUpperCase()}` : ""}` : null],
      ["Audio", chosenAudio() ? audioFormat(chosenAudio()) : null],
      ["Container", file()?.container?.toUpperCase()],
      ["File size", bytes(file()?.sizeBytes)],
      ...(work()?.ratings?.length
        ? work()!.ratings!.map((rating): [string, string] => [rating.name, `${rating.display}${rating.outOf ?? ""}`])
        : [["Community score", work()?.communityRating ? `${work()!.communityRating!.toFixed(1)}/10` : null] as [string, string | null]]),
    ];
    return rows.filter(([, value]) => value) as [string, string][];
  };
  const [tip, setTip] = createSignal("");
  const [factsFocused, setFactsFocused] = createSignal(false);
  // Restart comes and goes with progress, which leaves the Row's index off the button
  // holding focus, so the next press in a direction went nowhere. Read it again first.
  const focusedIndex = function (this: ElementNode) {
    const index = this.children.findIndex((child) => hasFocus(child));
    if (index !== -1) this.selected = index;
    return false;
  };
  const tipFor = (text: string) => (has: boolean) => setTip((shown) => (has ? text : shown === text ? "" : shown));

  const options = () => ({ editionId: editionId() ?? undefined, mediaFileId: mediaId() ?? undefined, audioStream: audio(), subtitleIndex: subtitle() });
  const start = (fromStart: boolean) => {
    const current = work();
    if (current) void playWork(current, { ...options(), fromStart });
    return true;
  };

  const toggleFavorite = () => {
    const current = work();
    if (current) void setFavorite(current, !known()?.favorite).then((done) => { if (done) setTip(favoriteLabel(known())); });
    return true;
  };
  const toggleWatched = () => {
    const current = work();
    if (current) void markWatched(current, !known()?.played).then(() => setTip(known()?.played ? UNWATCHED_LABEL : WATCHED_LABEL));
    return true;
  };
  // Begun but not finished, it can be marked either way. Unwatched clears the progress,
  // which takes this button away under focus, so focus goes to the one beside it.
  const begun = () => !known()?.played && canMarkUnwatched(known());
  let watchedButton: ElementNode | undefined;
  const startOver = () => {
    const current = work();
    if (current) void markWatched(current, false).then(() => {
      if (watchedButton && !watchedButton.destroyed && !begun()) watchedButton.setFocus();
      setTip(WATCHED_LABEL);
    });
    return true;
  };

  const [marks, setMarks] = createSignal<SmartMarks>(NO_MARKS);
  const canMark = () => canSmartMark(work());
  createEffect(on(() => params.id, (id) => { if (id) void loadSmartMarks(id).then(setMarks, () => {}); }));
  const markTip = (thisTv: boolean) => smartMarkTip(marks(), thisTv);
  const toggleMark = (thisTv: boolean) => {
    const current = work();
    if (current) void toggleSmartMark(current.id, thisTv, marks()).then((now) => { if (now) { setMarks(now); setTip(markTip(thisTv)); } });
    return true;
  };

  // Read once when opened: the values it picks would otherwise rebuild it mid-pick.
  const sheetFor = (kind: SheetKind) => {
    switch (kind) {
      case "edition": return { title: "Edition", choices: editions().map((item) => ({ value: item.id, label: editionLabel(item) })), value: editionId() ?? "", pick: (value: string) => setEditionId(value) };
      case "version": return { title: "Version", choices: files().map((item) => ({ value: item.id, label: fileLabel(item) })), value: mediaId() ?? "", pick: (value: string) => setMediaId(value) };
      case "audio": return { title: "Audio", choices: audioChoices(audioStreams()), value: String(audio() ?? 0), pick: (value: string) => setAudio(Number(value)) };
      case "subtitle": return { title: "Subtitles", choices: subtitleChoices(subtitleTracks()), value: subtitle() == null ? "off" : String(subtitle()), pick: (value: string) => setSubtitle(value === "off" ? null : Number(value)) };
    }
  };

  return (
    <view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={0}>
      {/* Keyed by id: fresh data for the same title updates the page in place rather than rebuilding it under the viewer's focus. */}
      <Show when={work()?.id} keyed fallback={
        <Show when={detail.error()} fallback={<TitleSkeleton top={HERO_TOP} poster={{ width: POSTER_WIDTH, height: HERO_ART }} infoX={INFO_X} buttonsY={HERO_BUTTONS_Y} heroHeight={HERO_HEIGHT} />}>
          <State areaWidth={PAGE_WIDTH} autofocus kind="error" title="This title is out of reach" message={detail.error()} action={() => void detail.refetch()} />
        </Show>
      }>
        {(_id: string) => (
          <>
            <Column autofocus width={PAGE_WIDTH} height={SCREEN.height * 2} scroll="always" gap={8}>
              <view width={PAGE_WIDTH} height={HERO_HEIGHT} forwardFocus={0}>
                <Row x={INFO_X} y={HERO_BUTTONS_Y} width={INFO_WIDTH} height={80} gap={18} scroll="auto" onLeft={focusedIndex} onRight={focusedIndex}>
                  <Show when={canPlay()}>
                    <Button
                      size="lg"
                      kind="primary"
                      icon="play"
                      busy={player.preparing === work()!.id}
                      label={playLabel(resumeMs())}
                      onEnter={() => start(false)}
                    />
                    <Show when={offersResume(resumeMs())}>
                      <Button size="lg" icon="clock-counter-clockwise" onFocused={tipFor(RESTART_LABEL)} onEnter={() => start(true)} />
                    </Show>
                  </Show>
                  {/* There from the start, so focus doesn't jump when the next episode is worked out. */}
                  <Show when={work()!.kind === "SERIES" || work()!.kind === "SEASON"}>
                    <Button
                      size="lg"
                      kind="primary"
                      icon="play"
                      busy={!upNext()}
                      label={upNext() ? upNextLabel(upNext()!) : "Play"}
                      onEnter={() => { const next = upNext(); if (next) void playWork(next.work); return true; }}
                    />
                  </Show>
                  <Button size="lg" icon={known()?.favorite ? "heart-fill" : "heart"} onFocused={tipFor(favoriteLabel(known()))} onEnter={toggleFavorite} />
                  <Button ref={(node: ElementNode) => { watchedButton = node; }} size="lg" icon={known()?.played ? "check-circle" : "check"} onFocused={tipFor(known()?.played ? UNWATCHED_LABEL : WATCHED_LABEL)} onEnter={toggleWatched} />
                  <Show when={begun()}>
                    <Button size="lg" icon="eye-slash" onFocused={tipFor(UNWATCHED_LABEL)} onEnter={startOver} />
                  </Show>
                  <Show when={canMark()}>
                    <Button size="lg" icon="sparkle" kind={marks().device ? "primary" : "glass"} onFocused={tipFor(markTip(false))} onEnter={() => toggleMark(false)} />
                    <Button size="lg" icon="television" kind={marks().here ? "primary" : "glass"} onFocused={tipFor(markTip(true))} onEnter={() => toggleMark(true)} />
                  </Show>
                  {/* Up to the season or the show, as the card's menu offers too. */}
                  <Show when={seasonOf()}>
                    {(id) => <Button size="lg" icon="list-numbers" onFocused={tipFor(parent.data()?.work?.title ? `Go to ${parent.data()!.work!.title}` : "Go to season")} onEnter={() => { navigate(`/works/${id()}`); return true; }} />}
                  </Show>
                  <Show when={showOf()}>
                    {(id) => <Button size="lg" icon="television-simple" onFocused={tipFor(work()!.kind === "SEASON" && parent.data()?.work?.title ? `Go to ${parent.data()!.work!.title}` : "Go to show")} onEnter={() => { navigate(`/works/${id()}`); return true; }} />}
                  </Show>
                  <Show when={editions().length > 1}>
                    <Button size="lg" icon="stack" label={edition()?.name || "Edition"} onEnter={() => { setSheet("edition"); return true; }} />
                  </Show>
                  <Show when={canPlay() && files().length > 1}>
                    <Button size="lg" icon="film-strip" label="Version" onEnter={() => { setSheet("version"); return true; }} />
                  </Show>
                  <Show when={canPlay() && audioStreams().length > 1}>
                    <Button size="lg" icon="translate" label="Audio" onEnter={() => { setSheet("audio"); return true; }} />
                  </Show>
                  <Show when={canPlay() && subtitleTracks().length > 0}>
                    <Button size="lg" icon="subtitles" label="Subtitles" onEnter={() => { setSheet("subtitle"); return true; }} />
                  </Show>
                </Row>
                <Artwork ref={(node: ElementNode) => { poster = node; }} work={work()!} kind={posterKind()} y={HERO_TOP + HERO_ART - posterHeight()} width={POSTER_WIDTH} height={posterHeight()} alpha={hidden(work()!.id, "title") ? 0.001 : 1} onLoaded={() => setPosterDrawn(true)} skipFocus />
                <view x={INFO_X} y={HERO_TOP} width={INFO_WIDTH} height={HERO_ART} display="flex" flexDirection="column" justifyContent="flexEnd" gap={14} skipFocus>
                  <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{titleCase(work()!.kind).toUpperCase()}</text>
                  <text width={INFO_WIDTH} contain="width" maxLines={2} lineHeight={84} fontSize={72} fontWeight={weight.bold}>{work()!.title}</text>
                  <view width={INFO_WIDTH} height={36} display="flex" gap={14} alignItems="center">
                    <Show when={work()!.communityRating}>
                      <Icon name="star" size={28} color={color.warning} />
                      <text fontSize={type.caption} fontWeight={weight.semibold} color={color.warning}>{work()!.communityRating?.toFixed(1)}</text>
                    </Show>
                    <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text2}>{metaParts()}</text>
                  </view>
                  <Show when={genres().length}>
                    <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{genres().join(" · ")}</text>
                  </Show>
                  <Show when={badges().length}>
                    <view width={INFO_WIDTH} height={34} display="flex" gap={10}>
                      <For each={badges()}>{(badge) => <Badge label={badge} />}</For>
                    </view>
                  </Show>
                  <Show when={work()!.tagline}>
                    <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.body} fontWeight={weight.semibold} color={color.text}>{work()!.tagline ?? ""}</text>
                  </Show>
                  <text width={1180} contain="width" maxLines={work()!.tagline ? 2 : 3} lineHeight={40} fontSize={type.body} color={color.text2}>{work()!.overview ?? ""}</text>
                </view>
                <Show when={canPlay() && resumePercent() > 0}>
                  <view x={INFO_X + 28} y={684} width={PROGRESS_WIDTH} height={6} borderRadius={3} color={color.surface3} skipFocus>
                    <view width={PROGRESS_WIDTH * resumePercent()} height={6} borderRadius={3} color={color.accent} />
                  </view>
                </Show>
                <text x={INFO_X} y={704} fontSize={22} color={color.text2}>{tip()}</text>
              </view>
              <Show when={arriving(work()!.id) && hasChildren(work()!)}>
                <ChildrenSkeleton kind={work()!.kind} />
              </Show>
              <Show when={!arriving(work()!.id)}>
              <Children work={work()!} marked={markedEpisodes()} onUpNext={setUpNext} />
              <Show when={stops().length}>
                <view width={PAGE_WIDTH} height={SECTION_HEAD + CHAPTER_HEIGHT + 40} forwardFocus={1}>
                  <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Chapters</text>
                  <ChapterRail y={SECTION_HEAD} width={PAGE_WIDTH - 64} rollout stops={stops()} trick={edition()?.trickplay} onChosen={(stop) => { if (work()) void playWork(work()!, { ...options(), positionMs: stop.positionMs }); }} />
                </view>
              </Show>
              <Show when={credits().length}>
                <view ref={fadeIn} width={PAGE_WIDTH} height={SECTION_HEAD + (crew().length ? 90 : 0) + CAST_HEIGHT + 40} forwardFocus={crew().length ? 2 : 1}>
                  <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Cast & Crew</text>
                  <Show when={crew().length}>
                    <view y={SECTION_HEAD - 6} width={PAGE_WIDTH - 64} height={70} display="flex" gap={56} skipFocus>
                      <For each={crew()}>
                        {([role, names]) => (
                          <view width={(PAGE_WIDTH - 64 - 56 * (crew().length - 1)) / crew().length} height={70}>
                            <text fontSize={20} fontWeight={weight.semibold} letterSpacing={2} color={color.text3}>{role.toUpperCase()}</text>
                            <text y={32} width={(PAGE_WIDTH - 64 - 56 * (crew().length - 1)) / crew().length} contain="width" maxLines={1} fontSize={type.caption}>{names}</text>
                          </view>
                        )}
                      </For>
                    </view>
                  </Show>
                  <Row y={SECTION_HEAD + (crew().length ? 90 : 0)} width={PAGE_WIDTH - 64} height={CAST_HEIGHT} gap={12} scroll="auto">
                    <For each={castCards()}>
                      {(person) => <CastCard name={person.name} detail={person.character ?? person.role ?? undefined} photo={person.photo?.url} onEnter={() => { navigate(`/search?q=${encodeURIComponent(person.name)}`); return true; }} />}
                    </For>
                  </Row>
                </view>
              </Show>
              {/* Focusable with nothing to do: the column only scrolls to what can take focus. So it says it has it. */}
              <Show when={facts().length}>
                <view ref={fadeIn} width={PAGE_WIDTH} height={SECTION_HEAD + Math.ceil(facts().length / 3) * FACT_ROW + 200} onEnter={() => true} onFocusChanged={setFactsFocused}>
                  <view x={-28} y={0} width={PAGE_WIDTH - 36} height={SECTION_HEAD + Math.ceil(facts().length / 3) * FACT_ROW + 52} borderRadius={radius.l} border={{ width: 3, color: color.light }} alpha={factsFocused() ? 1 : 0} transition={{ alpha: motion.fast }} skipFocus />
                  <text y={RING_INSET} height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Technical details</text>
                  <For each={facts()}>
                    {([term, value], position) => (
                      <view x={(position() % 3) * FACT_WIDTH} y={RING_INSET + SECTION_HEAD + Math.floor(position() / 3) * FACT_ROW} width={FACT_WIDTH - 32} height={FACT_ROW} skipFocus>
                        <text fontSize={20} fontWeight={weight.semibold} letterSpacing={2} color={color.text3}>{term.toUpperCase()}</text>
                        <text y={30} width={FACT_WIDTH - 32} contain="width" maxLines={1} fontSize={type.caption}>{value}</text>
                      </view>
                    )}
                  </For>
                </view>
              </Show>
              </Show>
            </Column>
            <Show when={work()!.kind === "PHOTO"}>
              <Artwork work={work()!} kind="poster" x={PAGE_WIDTH - 900} y={140} width={820} height={800} skipFocus />
            </Show>
          </>
        )}
      </Show>
      <Show when={sheet()} keyed>
        {(kind) => {
          const open = untrack(() => sheetFor(kind));
          return (
            <view x={-PAGE_X} width={SCREEN.width} height={SCREEN.height} forwardFocus={0}>
              <Sheet title={open.title} choices={open.choices} value={open.value} onPick={(value) => { open.pick(value); setSheet(null); }} onClose={() => setSheet(null)} />
            </view>
          );
        }}
      </Show>
    </view>
  );
}

