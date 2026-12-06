// SPDX-License-Identifier: AGPL-3.0-only
//
// The transport, over a video that lives behind the canvas. Timing rules are the
// web player's (web/src/components/Player.svelte): the timeline is in source time,
// a transcode's stream time zero being `startPositionMs` into it.

import { Row } from "@solidtv/solid/primitives";
import { activeElement, type ElementNode } from "@solidtv/solid";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from "solid-js";
import { timecode } from "$format";
import { MARK_PLAYED, REPORT_PROGRESS } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.js";
import { host } from "$lib/host.js";
import { pickImage, sized } from "$lib/images.js";
import { closePlayer, isAudioOnly, measured, nextSibling, type Playback, player, playWork, rememberQuality, restartSession, type SessionChange, stopSession } from "$lib/playback.js";
import { clearTransport, reportNow, setTransport, type Transport } from "$lib/remote.js";
import { chapterStops, PLAN_LABELS, SKIP_RUN_MS, skipLabel, skipRun, type SkipRun, subtitleBottom, subtitlePlace, TRANSCODE_REACH, type Stop } from "$player";
import { thumbAt } from "$lib/player/trickplay.js";
import type { AudioTrack, PlayerStats, VideoPlayer } from "$lib/player/types.js";
import { cueAt, parseVtt, type Cue } from "$lib/player/vtt.js";
import { app } from "$lib/session.js";
import { CAPTION_BACKGROUNDS, CAPTION_SIZES, changeSetting, settings, SKIP_STEPS } from "$lib/settings.js";
import { audioChoices, type Choice, isImageSubtitle, subtitleChoices } from "$tracks";
import type { StreamSummary, Work } from "$lib/types.js";
import { poll, toast } from "$lib/ui.js";
import { AutoQuality, decodeChoice, encodeChoice, frameLabel, megabits, ORIGINAL, sameChoice, type QualityChoice } from "$quality";
import { autoSkips, offerAt } from "$segments";
import { setUserData } from "$lib/watch.js";
import { fadeIn, richMotion } from "$lib/motion.js";
import { color, gradient, GUTTER, motion, radius, SCREEN, theater, toward, type, weight } from "../../theme.js";
import Artwork from "$components/Artwork.js";
import Button, { labelWidth } from "$components/Button.js";
import Icon from "$components/Icon.js";
import ChapterRail, { CHAPTER_HEIGHT } from "$components/player/ChapterRail.js";
import PlaybackInfo from "$components/player/PlaybackInfo.js";
import Timeline from "$components/player/Timeline.js";
import Sheet, { type SheetChoice } from "$components/Sheet.js";
import Spinner from "$components/Spinner.js";

const CHROME_MS = 4000;
const HEARTBEAT_MS = 15_000;
const HELD_STEP = 30;
// A linear transcode (copied video) only reaches as far as it has produced: within that,
// plus a little it will reach soon, a seek is native; further, a new session starting at
// the target beats waiting. An encode's playlist is the whole title, so every seek on it is native.
const SCRUB_COMMIT_MS = 600;
const BAR_WIDTH = SCREEN.width - GUTTER * 2;
const THUMB_WIDTH = 384;
const CAPTION_PAD = 10;
// How far the transport slides up to make room for the chapters below it.
const LIFT = CHAPTER_HEIGHT + 92;
const SCRIM = 460;
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
const PILL_PAD = 24;
// The skip buttons' step sits inside the arrow's ring at 0.3 of the icon: this size keeps it legible across a room.
const SKIP_ICON = 64;

const pictureSize = ({ width, height }: PlayerStats) => (width && height ? { width, height } : null);
const sourceText = (source: StreamSummary | null | undefined) => [frameLabel(source?.width, source?.height), megabits(source?.bitrateBps)].filter(Boolean).join(" · ");

export default function Player(props: { playback: Playback }) {
  const playback = () => props.playback;
  let video: VideoPlayer | null = null;
  let root: ElementNode | undefined;
  let controls: ElementNode | undefined;
  let chromeTimer: ReturnType<typeof setTimeout> | undefined;
  let heartbeat: ReturnType<typeof setInterval> | undefined;
  let countdownTimer: ReturnType<typeof setInterval> | undefined;
  let restartTimer: ReturnType<typeof setTimeout> | undefined;
  let scrubTimer: ReturnType<typeof setTimeout> | undefined;
  let runTimer: ReturnType<typeof setTimeout> | undefined;
  let run: SkipRun | null = null;
  let finalized = false;
  let closing = false;
  let switching = false;
  let cueIndex = 0;

  const [position, setPosition] = createSignal(0);
  const [length, setLength] = createSignal(0);
  const [paused, setPaused] = createSignal(false);
  const [waiting, setWaiting] = createSignal(true);
  const [chrome, setChrome] = createSignal(true);
  const [error, setError] = createSignal("");
  const [scrub, setScrub] = createSignal<number | null>(null);
  /** The seek bubble: whether a run of skips is counting, and its total. */
  const [running, setRunning] = createSignal(false);
  const [runLabel, setRunLabel] = createSignal("");
  const [restarting, setRestarting] = createSignal<number | null>(null);
  const [next, setNext] = createSignal<Work | null>(null);
  const [countdown, setCountdown] = createSignal<number | null>(null);
  const [tracks, setTracks] = createSignal<AudioTrack[]>([]);
  const [audioTrack, setAudioTrack] = createSignal(-1);
  const [sheet, setSheet] = createSignal<"audio" | "subtitle" | "settings" | "speed" | "skip" | "quality" | null>(null);
  // The settings row last opened, so Back from Quality, Speed or Skip by lands on it.
  const [settingsRow, setSettingsRow] = createSignal("quality");
  let settingsButton: ElementNode | undefined;
  const [info, setInfo] = createSignal(false);
  const [rate, setRate] = createSignal(1);
  const [buffered, setBuffered] = createSignal(0);
  const [chaptersOpen, setChaptersOpen] = createSignal(false);
  const [focusedStop, setFocusedStop] = createSignal<Stop | null>(null);
  // Recaps and intros skipped by themselves this title, by start, so seeking back plays them.
  const autoSkipped = new Set<number>();
  const [subtitleIndex, setSubtitleIndex] = createSignal<number | null>(untrack(() => props.playback.subtitleIndex ?? null));
  const [cues, setCues] = createSignal<Cue[]>([]);
  const [caption, setCaption] = createSignal("");
  /** The step of a ladder the engine is playing. */
  const [level, setLevel] = createSignal<{ height: number; bitrateBps: number } | null>(null);
  const [routeWidth, setRouteWidth] = createSignal(0);
  /** The picture's size once it's showing, for the bars around it. */
  const [frame, setFrame] = createSignal<{ width: number; height: number } | null>(null);

  const live = () => !!playback().live || !playback().workId;
  const edition = () => playback().edition;
  const transcoding = () => playback().route === "TRANSCODE";
  const offset = () => (transcoding() ? (playback().startPositionMs ?? 0) / 1000 : 0);
  const sessionId = () => playback().sessionId ?? playback().jobId;
  // A restart is a new `playback` with the same file; a memo is what tells the two apart.
  const mediaFileId = createMemo(() => playback().mediaFileId);
  const choice = (): QualityChoice => playback().quality ?? ORIGINAL;
  // One per title, so leaving the original holds across the sessions Auto opens.
  const auto = createMemo(on(mediaFileId, () => new AutoQuality()));
  const stepName = () => {
    const step = playback().adaptive ? level() : null;
    return step ? playback().qualities?.find((quality) => quality.height === step.height)?.label ?? `${step.height}p` : null;
  };
  const routeLabel = () => {
    const current = playback();
    if (current.route === "OPTIMIZED") return "Optimized";
    // A remux, or a transcode of the audio alone, still shows the original picture.
    if (current.route !== "TRANSCODE" || ["REMUX", "TRANSCODE_AUDIO"].indexOf(current.decision?.plan ?? "") >= 0) return choice().kind === "auto" ? "Auto · original" : "Direct";
    if (current.adaptive) return stepName() ? `Auto · ${stepName()}` : "Auto";
    const pinned = choice();
    return (pinned.kind === "pinned" && current.qualities?.find((quality) => quality.bitrateBps === pinned.bitrateBps)?.label) || "Transcoding";
  };
  const routeBox = () => Math.max(120, (routeWidth() || labelWidth(routeLabel(), 22)) + PILL_PAD * 2);
  const mediaTime = () => restarting() ?? offset() + (video?.position() ?? 0);
  const positionMs = () => Math.max(0, Math.round(mediaTime() * 1000));
  // The growing HLS duration would make the timeline creep; the runtime is the real length.
  const timeline = () => {
    const own = video?.duration() ?? 0;
    if (!transcoding()) return own;
    return (edition()?.runtimeMs ?? playback().work?.runtimeMs ?? 0) / 1000 || offset() + own;
  };
  const stops = () => chapterStops(realChapters(), !!edition()?.trickplay?.sheets?.length, edition()?.runtimeMs ?? playback().work?.runtimeMs);
  const realChapters = () => (edition()?.trickplay?.chapterCues?.length ? edition()!.trickplay!.chapterCues! : edition()?.chapters ?? []);
  const shown = () => scrub() ?? (focusedStop() ? focusedStop()!.positionMs / 1000 : position());
  const fraction = () => (length() > 0 ? Math.min(1, shown() / length()) : 0);
  // Skip what's playing, or play what's next once the credits run to the end.
  const offer = () => offerAt(edition()?.segments, position() * 1000, length() * 1000, next() != null);
  const skipping = () => {
    const found = offer();
    return found?.kind === "skip" ? found : null;
  };
  const delivered = () => playback().subtitles ?? [];
  // Measured ahead of the renderer, which would answer a frame late; Inter averages about half an em.
  const captionSize = () => CAPTION_SIZES[settings.captionSize];
  const captionLine = () => Math.round(captionSize() * 1.27);
  const captionBox = () => {
    const lines = caption().split("\n");
    const longest = lines.reduce((most, line) => Math.max(most, line.length), 0);
    return { width: Math.min(SCREEN.width - GUTTER * 2, longest * captionSize() * 0.52 + 48), height: lines.length * captionLine() + CAPTION_PAD * 2 };
  };
  // Clear of the controls while they show; otherwise inside the action-safe area.
  const captionY = () => {
    const picture = frame();
    const height = captionBox().height;
    const bottom = subtitleBottom(subtitlePlace(settings.captionPlace), {
      screen: SCREEN.height,
      picture: picture ? Math.min(SCREEN.height, (SCREEN.width * picture.height) / picture.width) : SCREEN.height,
      text: height,
      line: captionLine() + CAPTION_PAD * 2,
      pair: captionLine() * 2 + CAPTION_PAD * 2,
      floor: chrome() ? 300 : 54,
    });
    return SCREEN.height - bottom - height;
  };

  function showChrome(): void {
    setChrome(true);
    clearTimeout(chromeTimer);
    chromeTimer = setTimeout(() => { if (!video?.paused() && scrub() == null && !sheet() && !chaptersOpen()) hideChrome(); }, CHROME_MS);
  }

  // Focus comes along, or a key would act on buttons nobody can see.
  function hideChrome(): void {
    clearTimeout(chromeTimer);
    setChrome(false);
    if (controlsFocused()) root?.setFocus();
  }

  async function report(state: "PLAYING" | "PAUSED" | "STOPPED"): Promise<void> {
    const workId = playback().workId;
    if (!workId || live() || restarting() != null) return;
    try {
      const data = await request(REPORT_PROGRESS, { id: workId, position: positionMs(), state });
      setUserData(workId, data.reportProgress);
    } catch { /* best effort */ }
  }

  async function finish(): Promise<void> {
    if (finalized) return;
    finalized = true;
    clearInterval(heartbeat);
    await report("STOPPED");
    await stopSession(sessionId());
  }

  async function close(): Promise<void> {
    if (closing) return;
    closing = true;
    // The lights come up: the video and controls go to black before the page returns.
    if (richMotion()) {
      player.veiled = true;
      await new Promise((resolve) => setTimeout(resolve, theater.out.duration));
    }
    await finish();
    closePlayer();
    player.veiled = false;
  }

  async function playNext(): Promise<void> {
    const target = next();
    cancelCountdown();
    if (!target) return close();
    await finish();
    if (!(await playWork(target, { fromStart: true }))) closePlayer();
  }

  function startCountdown(): void {
    setCountdown(settings.upNextSeconds);
    showChrome();
    // The card says OK plays it, which a focused button would otherwise take.
    if (controlsFocused() && !sheet()) root?.setFocus();
    countdownTimer = setInterval(() => {
      const left = (countdown() ?? 1) - 1;
      setCountdown(left);
      if (left <= 0) void playNext();
    }, 1000);
  }
  function cancelCountdown(): void {
    clearInterval(countdownTimer);
    countdownTimer = undefined;
    setCountdown(null);
  }

  // ---- stream lifecycle -----------------------------------------------------
  createEffect(on(() => playback().url, (url) => {
    finalized = false;
    setError("");
    setWaiting(true);
    setLevel(null);
    untrack(() => auto().settle());
    let disposed = false;
    let current: VideoPlayer | null = null;
    onCleanup(() => {
      disposed = true;
      clearInterval(heartbeat);
      const estimate = current?.stats().bandwidthBps;
      if (estimate) measured.bandwidthBps = estimate;
      current?.destroy();
      if (video === current) video = null;
    });
    void host.createPlayer().then((created) => {
      if (disposed) { created.destroy(); return; }
      current = created;
      video = created;
      created.on((event) => {
        switch (event.type) {
          case "ready":
            setLength(timeline());
            created.setRate(rate());
            break;
          case "playing":
            setFrame(pictureSize(created.stats()));
            setRestarting(null);
            auto().resumed();
            setWaiting(false);
            setPaused(false);
            clearInterval(heartbeat);
            void report("PLAYING");
            reportNow();
            heartbeat = setInterval(() => void report("PLAYING"), HEARTBEAT_MS);
            break;
          case "paused":
            if (restarting() != null) break;
            setPaused(true);
            clearInterval(heartbeat);
            if (!finalized) void report("PAUSED");
            reportNow();
            showChrome();
            break;
          case "waiting":
            setWaiting(true);
            if (restarting() == null) auto().stalled();
            reportNow();
            break;
          case "seeking":
            auto().settle();
            break;
          case "level":
            setLevel({ height: event.height, bitrateBps: event.bitrateBps });
            break;
          case "time":
            if (restarting() != null) break;
            setPosition(mediaTime());
            setLength(timeline());
            setBuffered(offset() + created.buffered());
            const skip = skipping();
            if (settings.autoSkip && skip && autoSkips(skip.segment.kind) && !autoSkipped.has(skip.segment.startMs)) {
              autoSkipped.add(skip.segment.startMs);
              seekTo(skip.segment.endMs / 1000);
            }
            if (cues().length) {
              const found = cueAt(cues(), created.position(), cueIndex);
              cueIndex = found.index;
              setCaption(found.text);
            }
            if (app.playbackPrefs.autoplayNext && offer()?.kind === "next" && countdown() == null && !countdownTimer && !created.paused()) startCountdown();
            break;
          case "ended":
            // The server infers completion from progress, but only with a known runtime.
            if (playback().workId && !live()) {
              const workId = playback().workId!;
              request(MARK_PLAYED, { id: workId }).then((data) => setUserData(workId, data.markPlayed), () => {});
            }
            if (next() && app.playbackPrefs.autoplayNext) void playNext(); else void close();
            break;
          case "tracks":
            setTracks(event.tracks);
            setAudioTrack(event.current);
            break;
          case "error":
            setError(event.message);
            setWaiting(false);
            break;
        }
      });
      // Stream time: a linear transcode starts near the resume point already, anything else starts there.
      const startSeconds = Math.max(0, (playback().resumeMs ?? 0) / 1000 - offset());
      return created.load({ url, hls: playback().route !== "DIRECT", live: live(), audioStream: playback().audioStream, startSeconds, bandwidthBps: measured.bandwidthBps });
    }).catch(() => { if (!disposed) setError("This device has no way to play this stream."); });
  }));

  // The next episode: this component stays mounted, and starts over.
  createEffect(on(mediaFileId, () => {
    setSubtitleIndex(playback().subtitleIndex ?? null);
    setPosition((playback().resumeMs ?? 0) / 1000);
    setTracks([]);
    setFrame(null);
    cancelCountdown();
    autoSkipped.clear();
    setFocusedStop(null);
    setChaptersOpen(false);
  }, { defer: true }));

  createEffect(on(() => playback().work, (work) => {
    setNext(null);
    if (!work || untrack(live)) return;
    let stale = false;
    onCleanup(() => { stale = true; });
    void nextSibling(work).then((item) => { if (!stale) setNext(item); });
  }));

  // Captions draw on the canvas, from the file the server converted. A burned-in track has none to fetch.
  createEffect(() => {
    const index = subtitleIndex();
    const burned = playback().burnedSubtitle;
    setCues([]);
    setCaption("");
    cueIndex = 0;
    if (index == null || burned != null) return;
    const track = delivered().find((item) => item.index === index);
    if (!track) return;
    let stale = false;
    onCleanup(() => { stale = true; });
    fetch(track.url).then((response) => response.text()).then((text) => { if (!stale) setCues(parseVtt(text)); }).catch(() => { if (!stale) toast("Those subtitles couldn’t be loaded.", "error"); });
  });

  // Paused or not: a film left paused still shouldn't wake to a screensaver, and leaving ends it.
  const returnTo = untrack(activeElement) as ElementNode | undefined;
  // What another of the viewer's devices may do to this player; each answers on screen as a key would.
  const transport: Transport = {
    play: () => { video?.play(); showChrome(); },
    pause: () => { video?.pause(); showChrome(); },
    seekTo: (seconds) => { seekTo(seconds); showChrome(); reportNow(); },
    stop: () => void close(),
    finish,
    state: () => {
      const workId = playback().workId;
      if (!workId || live()) return null;
      const state = waiting() ? "BUFFERING" : paused() ? "PAUSED" : "PLAYING";
      return { workId, state, positionMs: positionMs(), durationMs: length() > 0 ? Math.round(length() * 1000) : null };
    },
  };
  onMount(() => {
    root?.setFocus();
    showChrome();
    host.keepAwake?.(true);
    setTransport(transport);
  });
  onCleanup(() => {
    clearTransport(transport);
    host.keepAwake?.(false);
    if (returnTo && !returnTo.destroyed) returnTo.setFocus();
    clearTimeout(chromeTimer);
    clearTimeout(restartTimer);
    clearTimeout(scrubTimer);
    clearTimeout(runTimer);
    clearInterval(countdownTimer);
    clearInterval(heartbeat);
    // Whatever closed us, the server should stop encoding.
    void finish();
  });

  // ---- controls -------------------------------------------------------------
  function toggle(): void {
    if (!video) return;
    if (video.paused()) video.play(); else video.pause();
    showChrome();
  }

  function restartAt(target: number): void {
    setRestarting(target);
    setWaiting(true);
    clearTimeout(restartTimer);
    // Debounced so a run of skips opens one session, not several.
    restartTimer = setTimeout(async () => {
      clearInterval(heartbeat);
      if (!(await restartSession(playback().burnedSubtitle ?? null, Math.round(target * 1000)))) {
        setRestarting(null);
        setWaiting(false);
      }
    }, 350);
  }

  function seekTo(seconds: number): void {
    if (!video || live()) return;
    const target = Math.max(0, Math.min(length() || seconds, seconds));
    setPosition(target);
    const local = target - offset();
    if (!transcoding() || (local >= 0 && local <= video.seekableEnd() + TRANSCODE_REACH)) {
      clearTimeout(restartTimer);
      if (restarting() == null) video.seek(local);
      else restartAt(target);
      return;
    }
    restartAt(target);
  }

  // The viewer's own skips grow the playhead into a bubble counting the run's total; it
  // settles once they stop. Seeks from elsewhere (chapters, Skip intro, Connect) don't count.
  function countSkip(seconds: number): void {
    run = skipRun(run, seconds, Date.now());
    setRunLabel(skipLabel(run.total));
    setRunning(true);
    clearTimeout(runTimer);
    runTimer = setTimeout(() => { run = null; setRunning(false); }, SKIP_RUN_MS);
    // CHROME_MS outlasts the run and its settling, so the rail stays up to show it.
    showChrome();
  }

  function skipBy(seconds: number): boolean {
    seekTo(position() + seconds);
    countSkip(seconds);
    return true;
  }

  // A held key walks the scrub head; the seek lands when it stops, so the decoder isn't asked for every step.
  function nudge(direction: number, repeat: boolean): boolean {
    if (live()) { showChrome(); return true; }
    const step = repeat ? HELD_STEP : settings.skipStep;
    countSkip(direction * step);
    setScrub(Math.max(0, Math.min(length() || Infinity, (scrub() ?? position()) + direction * step)));
    showChrome();
    clearTimeout(scrubTimer);
    scrubTimer = setTimeout(() => {
      const target = scrub();
      setScrub(null);
      if (target != null) seekTo(target);
      showChrome();
    }, SCRUB_COMMIT_MS);
    return true;
  }

  const onBack = () => {
    if (sheet()) { setSheet(null); return true; }
    if (chaptersOpen()) { closeChapters(); return true; }
    if (scrub() != null) { clearTimeout(scrubTimer); setScrub(null); showChrome(); return true; }
    if (countdown() != null) { cancelCountdown(); return true; }
    if (info()) { setInfo(false); return true; }
    if (chrome() && !paused() && controlsFocused()) { hideChrome(); return true; }
    void close();
    return true;
  };

  // The transport is a stack: the rail, the buttons under it, the chapters under those.
  // Off the top of it, the overlay goes away.
  const [controlsFocused, setControlsFocused] = createSignal(false);
  const focusControls = () => { showChrome(); controls?.setFocus(); return true; };
  function openChapters(): void {
    setChaptersOpen(true);
    showChrome();
  }
  function closeChapters(): void {
    setChaptersOpen(false);
    setFocusedStop(null);
    focusControls();
  }
  function goUp(): boolean {
    if (chaptersOpen()) closeChapters();
    else if (controlsFocused()) { root?.setFocus(); showChrome(); }
    else if (chrome()) hideChrome();
    else showChrome();
    return true;
  }
  function goDown(): boolean {
    if (chaptersOpen()) return true;
    if (!controlsFocused()) return focusControls();
    if (!live() && stops().length) openChapters(); else showChrome();
    return true;
  }
  function chooseStop(stop: Stop): void {
    setChaptersOpen(false);
    setFocusedStop(null);
    root?.setFocus();
    seekTo(stop.positionMs / 1000);
    showChrome();
  }
  function onEnter(): boolean {
    const skip = skipping();
    if (skip) seekTo(skip.segment.endMs / 1000);
    else if (countdown() != null) void playNext();
    else if (!chrome()) showChrome();
    else toggle();
    return true;
  }
  const pickSpeed = (value: string) => { setRate(Number(value)); video?.setRate(Number(value)); };

  // ---- trickplay ------------------------------------------------------------
  const preview = createMemo(() => {
    const time = scrub();
    const data = edition()?.trickplay;
    if (time == null || !data) return null;
    const texture = thumbAt(data, time * 1000);
    return texture ? { texture, height: THUMB_WIDTH * (data.thumbHeight / data.thumbWidth) } : null;
  });
  const headX = () => GUTTER + BAR_WIDTH * fraction();
  const thumbX = () => Math.max(GUTTER, Math.min(SCREEN.width - GUTTER - THUMB_WIDTH, headX() - THUMB_WIDTH / 2));
  const stopAt = (ms: number) => {
    let found: Stop | null = null;
    for (const stop of realChapters()) if (stop.positionMs <= ms) found = stop;
    return found;
  };
  const chapterName = () => stopAt(shown() * 1000)?.title ?? "";
  const marks = () => (length() > 0 ? realChapters().filter((stop) => stop.positionMs > 0).map((stop) => stop.positionMs / 1000 / length()) : []);
  const zones = () => (length() > 0 ? (edition()?.segments ?? []).map((s) => ({ from: s.startMs / 1000 / length(), to: Math.min(1, s.endMs / 1000 / length()) })) : []);
  const lift = () => (chaptersOpen() ? -LIFT : 0);
  // ---- track pickers --------------------------------------------------------
  const audioOptions = () => (tracks().length > 1 ? tracks().map((track) => ({ value: String(track.id), label: track.label })) : audioChoices(playback().audioStreams));
  const pickAudio = (value: string) => {
    if (tracks().length > 1) { video?.setAudioTrack(Number(value)); return; }
    // A transcode carries one track; another means a new session.
    void restartSession(playback().burnedSubtitle ?? null, positionMs(), { audioStream: Number(value) });
  };
  const pickSubtitle = (value: string) => {
    const index = value === "off" ? null : Number(value);
    setSubtitleIndex(index);
    const track = index == null ? null : playback().subtitleTracks?.[index];
    const needsBurn = index != null && (isImageSubtitle(track) || !delivered().some((item) => item.index === index));
    // Text tracks switch in place; entering or leaving burn-in needs a new session.
    if (needsBurn || playback().burnedSubtitle != null) void restartSession(needsBurn ? index : null, positionMs());
  };
  // ---- quality --------------------------------------------------------------
  async function changeQuality(change: SessionChange, message?: string): Promise<void> {
    if (switching) return;
    switching = true;
    const at = positionMs();
    // Held where it was, as for a far seek, until the new session plays.
    setRestarting(at / 1000);
    setWaiting(true);
    clearInterval(heartbeat);
    if (await restartSession(playback().burnedSubtitle ?? null, at, change)) {
      if (message) toast(message);
    } else {
      setRestarting(null);
      setWaiting(false);
    }
    switching = false;
  }
  const pickQuality = (value: string) => {
    const next = decodeChoice(value);
    rememberQuality(next);
    if (!sameChoice(next, choice())) void changeQuality({ quality: next });
  };
  const qualityOptions = (): Choice[] => [
    { value: "original", label: "Original", hint: sourceText(playback().decision?.source) },
    { value: "auto", label: "Auto", hint: "Adapts to your connection" },
    ...(playback().qualities ?? []).map((quality) => ({ value: encodeChoice({ kind: "pinned", bitrateBps: quality.bitrateBps }), label: quality.label, hint: megabits(quality.bitrateBps) })),
  ];
  const qualityName = () => qualityOptions().find((option) => option.value === encodeChoice(choice()))?.label ?? "Original";

  // ---- settings -------------------------------------------------------------
  // Grouped behind one button, as on the web, so the transport keeps to what's reached for mid-film.
  const settingsChoices = (): SheetChoice[] => [
    ...(canPickQuality() ? [{ value: "quality", label: "Quality", hint: qualityName(), more: true, on: false }] : []),
    ...(!live() ? [{ value: "speed", label: "Speed", hint: rate() === 1 ? "Normal" : `${rate()}×`, more: true, on: false }] : []),
    ...(!live() ? [{ value: "skip", label: "Skip by", hint: `${settings.skipStep} seconds`, more: true, on: false }] : []),
    ...(backdropArt() ? [{ value: "backdrop", label: "Blurred background", hint: "The title's art where the picture leaves bars", on: settings.playerBackdrop }] : []),
    { value: "info", label: "Playback info", on: info() },
  ];
  const pickSetting = (value: string) => {
    setSettingsRow(value);
    if (value === "quality" || value === "speed" || value === "skip") { setSheet(value); return; }
    if (value === "backdrop") changeSetting("playerBackdrop", !settings.playerBackdrop);
    else if (value === "info") setInfo(!info());
    setSheet(null);
    showChrome();
  };
  const qualityInfo = () => {
    const chosen = choice();
    const name = chosen.kind === "auto" ? "Auto" : chosen.kind === "original" ? "Original" : "Pinned";
    const step = stepName() ?? (chosen.kind === "pinned" ? playback().qualities?.find((quality) => quality.bitrateBps === chosen.bitrateBps)?.label : null);
    return step ? `${name} · ${step}${level()?.bitrateBps ? ` at ${megabits(level()!.bitrateBps)}` : ""}` : name;
  };
  // Auto moves between the original and the ladder; along the ladder, the engine adapts.
  createEffect(() => {
    if (choice().kind !== "auto" || live()) return;
    onCleanup(poll(() => {
      if (switching || restarting() != null || !video || video.paused()) return;
      const current = playback();
      // Once the original has been left, a session that still isn't a ladder had none to give.
      if (!current.adaptive && !current.leftOriginal && auto().struggling()) {
        auto().leftOriginal();
        void changeQuality({ leftOriginal: true }, "Lowered the quality to keep up with your connection");
      } else if (current.adaptive && current.leftOriginal && auto().recovered(video.stats().bandwidthBps, current.decision?.source?.bitrateBps)) {
        void changeQuality({ leftOriginal: false }, "Back to the original quality");
      }
    }, 1000));
  });

  const canPickAudio = () => !live() && audioOptions().length > 1;
  const canPickQuality = () => !live() && (playback().qualities?.length ?? 0) > 0;
  const canPickSubtitles = () => !live() && (playback().subtitleTracks?.length ?? 0) > 0;
  const art = () => (isAudioOnly(playback().work) ? pickImage(playback().work?.images, "poster") : null);
  // The video is under the canvas, so the art can only go where the picture isn't: all of
  // the screen until it shows, then the bars it leaves. A tiny image stretched is the blur.
  const backdropArt = () => (art() ? null : pickImage(playback().work?.images, "backdrop"));
  const backdrop = () => (settings.playerBackdrop ? backdropArt() : null);
  const bars = () => {
    const picture = frame();
    if (!picture) return waiting() ? [{ x: 0, y: 0, width: SCREEN.width, height: SCREEN.height }] : [];
    const aspect = picture.width / picture.height;
    const screen = SCREEN.width / SCREEN.height;
    if (Math.abs(aspect - screen) < 0.01) return [];
    if (aspect > screen) {
      const band = (SCREEN.height - SCREEN.width / aspect) / 2;
      return [{ x: 0, y: 0, width: SCREEN.width, height: band }, { x: 0, y: SCREEN.height - band, width: SCREEN.width, height: band }];
    }
    const band = (SCREEN.width - SCREEN.height * aspect) / 2;
    return [{ x: 0, y: 0, width: band, height: SCREEN.height }, { x: SCREEN.width - band, y: 0, width: band, height: SCREEN.height }];
  };

  return (
    <view
      ref={(node: ElementNode) => {
        root = node;
        // The controls come up once the lights are going down (App dims the page).
        fadeIn(node, { ...theater.controlsIn, delay: theater.controlsAfter });
      }}
      width={SCREEN.width}
      height={SCREEN.height}
      zIndex={120}
      onBack={onBack}
      onEnter={onEnter}
      onLeft={(event: KeyboardEvent) => nudge(-1, !!event?.repeat)}
      onRight={(event: KeyboardEvent) => nudge(1, !!event?.repeat)}
      onUp={goUp}
      onDown={goDown}
      onPlayPause={() => { toggle(); return true; }}
      onPlay={() => { video?.play(); showChrome(); return true; }}
      onPause={() => { video?.pause(); return true; }}
      onStop={() => { void close(); return true; }}
      onFastForward={(event: KeyboardEvent) => nudge(1, !!event?.repeat)}
      onRewind={(event: KeyboardEvent) => nudge(-1, !!event?.repeat)}
    >
      <Show when={backdrop()} keyed>
        {(url) => (
          <For each={bars()}>
            {(bar) => (
              <view x={bar.x} y={bar.y} width={bar.width} height={bar.height} clipping skipFocus>
                <view x={-bar.x} y={-bar.y} width={SCREEN.width} height={SCREEN.height} src={sized(url, 32, 18)} alpha={0.25} />
              </view>
            )}
          </For>
        )}
      </Show>

      <Show when={art()}>
        <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
        <view src={sized(art()!, 640, 640)} x={(SCREEN.width - 640) / 2} y={120} width={640} height={640} borderRadius={radius.l} skipFocus />
      </Show>

      <Show when={caption() && !chaptersOpen()}>
        <view x={(SCREEN.width - captionBox().width) / 2} y={captionY()} width={captionBox().width} height={captionBox().height} borderRadius={radius.s} color={CAPTION_BACKGROUNDS[settings.captionBackground]} transition={{ y: motion.out }} skipFocus>
          <text y={CAPTION_PAD} width={captionBox().width} contain="width" textAlign="center" lineHeight={captionLine()} fontSize={captionSize()} fontWeight={weight.semibold}>{caption()}</text>
        </view>
      </Show>

      <Show when={waiting() && !error()}>
        <Spinner x={SCREEN.width / 2 - 36} y={SCREEN.height / 2 - 36} />
      </Show>

      <Show when={error()}>
        <view x={SCREEN.width / 2 - 460} y={SCREEN.height / 2 - 120} width={920} height={240} borderRadius={radius.l} color={0x16181ef2} skipFocus>
          <Icon name="warning-circle" size={56} x={432} y={32} color={color.danger} />
          <text y={104} width={920} contain="width" textAlign="center" fontSize={type.lead} fontWeight={weight.semibold}>{error()}</text>
          <text y={164} width={920} contain="width" textAlign="center" fontSize={type.caption} color={color.text2}>Press Back to return.</text>
        </view>
      </Show>

      {/* Left and Right off either end of the buttons mustn't reach the scrub handlers above. */}
      <view width={SCREEN.width} height={SCREEN.height} alpha={chrome() ? 1 : 0} transition={{ alpha: motion.out }} forwardFocus={3} onLeft={controlsFocused} onRight={controlsFocused}>
        <view width={SCREEN.width} height={240} linearGradient={gradient([0x000000cc, 0x00000000], toward.down)} skipFocus />
        <view y={SCREEN.height - SCRIM + lift()} width={SCREEN.width} height={SCRIM + LIFT} linearGradient={gradient([0x00000000, 0x000000a6, 0x000000eb, 0x000000f2], toward.down, [0, (SCRIM * 0.45) / (SCRIM + LIFT), (SCRIM * 0.8) / (SCRIM + LIFT), 1])} transition={{ y: motion.out }} skipFocus />
        <view skipFocus>
          <text x={GUTTER} y={52} width={1400} contain="width" maxLines={1} fontSize={type.title} fontWeight={weight.bold}>{playback().title}</text>
          <text x={GUTTER} y={108} fontSize={type.caption} color={color.text2}>{playback().subtitle ?? (live() ? "Live" : "")}</text>
          <Show when={live()}>
            <view x={GUTTER} y={150} width={16} height={16} borderRadius={8} color={color.live} />
          </Show>
          <view x={SCREEN.width - GUTTER - routeBox()} y={56} width={routeBox()} height={48} borderRadius={24} color={color.clear} border={{ width: 2, color: 0xffffff4d }}>
            <text x={(routeBox() - (routeWidth() || labelWidth(routeLabel(), 22))) / 2} height={48} lineHeight={48} verticalAlign="middle" fontSize={22} fontWeight={weight.semibold} color={color.text2} onEvent={{ loaded: (_node: ElementNode, event: any) => { if (event) setRouteWidth(event.dimensions.w); } }}>{routeLabel()}</text>
          </view>
        </view>
        <view y={lift()} width={SCREEN.width} height={SCREEN.height} transition={{ y: motion.out }} forwardFocus={1}>
          <view skipFocus>
            <Show when={!live()}>
              <text x={GUTTER} y={SCREEN.height - 232} fontSize={type.caption} fontWeight={weight.semibold}>{`${timecode(shown() * 1000)} / ${timecode(length() * 1000)}`}</text>
              <text x={SCREEN.width / 2 - 500} y={SCREEN.height - 232} width={1000} contain="width" textAlign="center" maxLines={1} fontSize={type.caption} color={color.text2}>{chapterName()}</text>
              <text x={SCREEN.width - GUTTER - 240} y={SCREEN.height - 232} width={240} contain="width" textAlign="right" fontSize={type.caption} color={color.text2}>{`-${timecode((length() - shown()) * 1000)}`}</text>
              <Timeline
                x={GUTTER}
                y={SCREEN.height - 200}
                width={BAR_WIDTH}
                played={fraction()}
                buffered={length() > 0 ? Math.min(1, buffered() / length()) : 0}
                marks={marks()}
                zones={zones()}
                active={!controlsFocused() && !chaptersOpen()}
                bubble={running()}
                label={runLabel()}
              />
            </Show>
            <Show when={preview()}>
              {(thumb) => (
                <view x={thumbX()} y={SCREEN.height - 250 - thumb().height} width={THUMB_WIDTH} height={thumb().height} borderRadius={radius.s} texture={thumb().texture} />
              )}
            </Show>
          </view>
          <Row
            ref={(node: ElementNode) => { controls = node; }}
            x={GUTTER}
            y={SCREEN.height - 136}
            width={BAR_WIDTH}
            height={80}
            gap={18}
            scroll="none"
            onFocusChanged={(has: boolean) => { setControlsFocused(has); if (has) showChrome(); }}
            onLeft={() => { showChrome(); return false; }}
            onRight={() => { showChrome(); return false; }}
          >
            <Button icon={paused() ? "play" : "pause"} size="lg" onEnter={() => { toggle(); return true; }} />
            <Show when={!live()}>
              <Button icon="arrow-counter-clockwise" iconSize={SKIP_ICON} iconText={String(settings.skipStep)} size="lg" onEnter={() => skipBy(-settings.skipStep)} />
              <Button icon="arrow-clockwise" iconSize={SKIP_ICON} iconText={String(settings.skipStep)} size="lg" onEnter={() => skipBy(settings.skipStep)} />
            </Show>
            <Show when={next()}>
              <Button icon="skip-forward" size="lg" label="Next" onEnter={() => { void playNext(); return true; }} />
            </Show>
            <Show when={canPickAudio()}>
              <Button icon="translate" size="lg" label="Audio" onEnter={() => { setSheet("audio"); return true; }} />
            </Show>
            <Show when={canPickSubtitles()}>
              <Button icon="subtitles" size="lg" label="Subtitles" onEnter={() => { setSheet("subtitle"); return true; }} />
            </Show>
            <Button ref={(node: ElementNode) => { settingsButton = node; }} icon="gear" size="lg" label="Settings" onEnter={() => { setSheet("settings"); return true; }} />
          </Row>
          <Show when={!live() && stops().length}>
            <view x={GUTTER} y={SCREEN.height - 48} width={400} height={36} skipFocus>
              <Icon name="caret-down" size={26} y={5} color={color.text3} alpha={chaptersOpen() ? 0 : 1} />
              <text x={chaptersOpen() ? 0 : 34} height={36} lineHeight={36} fontSize={22} fontWeight={weight.semibold} color={color.text3}>{realChapters().length ? "Chapters" : "Scenes"}</text>
            </view>
            <Show when={chaptersOpen()}>
              <ChapterRail
                x={GUTTER}
                y={SCREEN.height}
                width={BAR_WIDTH}
                stops={stops()}
                scenes={!realChapters().length}
                trick={edition()?.trickplay}
                playhead={position()}
                takeFocus
                onFocused={setFocusedStop}
                onChosen={chooseStop}
              />
            </Show>
          </Show>
        </view>
      </view>

      {/* Outside the overlay: they matter whether it's showing or not, and OK takes them. */}
      <Show when={skipping()} keyed>
        {(skip) => {
          const width = 76 + labelWidth(skip.label, type.body) + 34;
          return (
            <view x={SCREEN.width - GUTTER - width} y={chrome() ? SCREEN.height - 310 : SCREEN.height - 140} width={width} height={76} borderRadius={38} color={controlsFocused() ? 0xffffff24 : color.light} transition={{ y: motion.out, color: motion.fast }} skipFocus>
              <Icon name="skip-forward" size={32} x={30} y={22} color={controlsFocused() ? color.text : color.lightInk} />
              <text x={76} height={76} lineHeight={76} fontSize={type.body} fontWeight={weight.semibold} color={controlsFocused() ? color.text : color.lightInk}>{skip.label}</text>
            </view>
          );
        }}
      </Show>
      <Show when={countdown() != null && next()}>
        {(upNext) => (
          <view x={SCREEN.width - GUTTER - 720} y={SCREEN.height - 480} width={720} height={190} borderRadius={radius.l} color={0x0c0e12f2} border={{ width: 2, color: color.lineStrong }} skipFocus>
            <Artwork work={upNext()} kind="thumb" x={20} y={20} width={266} height={150} />
            <text x={306} y={24} fontSize={22} fontWeight={weight.semibold} color={color.accent}>{`Up next in ${countdown()}`}</text>
            <text x={306} y={60} width={390} contain="width" maxLines={2} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold}>{upNext().title}</text>
            <text x={306} y={138} width={390} contain="width" maxLines={1} fontSize={20} color={color.text3}>OK plays it · Back keeps watching</text>
          </view>
        )}
      </Show>

      <Show when={info()}>
        <PlaybackInfo x={GUTTER} y={160} playback={playback()} quality={live() ? undefined : qualityInfo()} stats={() => video?.stats() ?? null} buffered={() => (video ? video.buffered() - video.position() : 0)} live={live()} />
      </Show>

      <Show when={sheet() === "audio"}>
        <Sheet title="Audio" choices={audioOptions()} value={tracks().length > 1 ? String(audioTrack()) : String(playback().audioStream ?? 0)} onPick={(value) => { pickAudio(value); setSheet(null); showChrome(); }} onClose={() => setSheet(null)} />
      </Show>
      <Show when={sheet() === "subtitle"}>
        <Sheet title="Subtitles" choices={subtitleChoices(playback().subtitleTracks)} value={subtitleIndex() == null ? "off" : String(subtitleIndex())} onPick={(value) => { pickSubtitle(value); setSheet(null); showChrome(); }} onClose={() => setSheet(null)} />
      </Show>
      <Show when={sheet() === "settings"}>
        <Sheet title="Settings" choices={settingsChoices()} value={settingsRow()} returnTo={settingsButton} onPick={pickSetting} onClose={() => setSheet(null)} />
      </Show>
      <Show when={sheet() === "quality"}>
        <Sheet title="Quality" choices={qualityOptions()} value={encodeChoice(choice())} returnTo={settingsButton} onPick={(value) => { pickQuality(value); setSheet(null); showChrome(); }} onClose={() => setSheet("settings")} />
      </Show>
      <Show when={sheet() === "speed"}>
        <Sheet title="Speed" choices={SPEEDS.map((value) => ({ value: String(value), label: value === 1 ? "Normal" : `${value}×` }))} value={String(rate())} returnTo={settingsButton} onPick={(value) => { pickSpeed(value); setSheet(null); showChrome(); }} onClose={() => setSheet("settings")} />
      </Show>
      <Show when={sheet() === "skip"}>
        <Sheet title="Skip by" subtitle="Each press of Left or Right, and the skip buttons" choices={SKIP_STEPS.map((seconds) => ({ value: String(seconds), label: `${seconds} seconds` }))} value={String(settings.skipStep)} returnTo={settingsButton} onPick={(value) => { changeSetting("skipStep", Number(value)); setSheet(null); showChrome(); }} onClose={() => setSheet("settings")} />
      </Show>
    </view>
  );
}
