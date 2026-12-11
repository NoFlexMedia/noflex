<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import { quintOut } from "svelte/easing";
  import { activeElement, type ElementNode } from "svelte-tv-native";
  import { BakedGradient, FocusScope, Row } from "svelte-tv-native/primitives";
  import { fade } from "svelte-tv-native/transition";
  import { CachePolicy } from "houdini/runtime";
  import { timecode } from "$format";
  import { clampSpeed, SPEED_DEFAULT, SPEED_PRESETS, SPEED_STEPPER, speedLabel } from "$listening";
  import { chapterStops, clampSubtitleShift, createHeldSeek, createSeekBubble, subtitleBottom, subtitlePlace, subtitleTiming, TRANSCODE_REACH, type SeekBubbleState, type Stop } from "$player";
  import { AutoQuality, decodeChoice, encodeChoice, frameLabel, megabits, ORIGINAL, sameChoice } from "$quality";
  import { offerAt, skipAction, type Segment as SharedSegment } from "$segments";
  import { audioChoices, isImageSubtitle, subtitleChoices } from "$tracks";
  import { MARK_PLAYED, MEDIA_FILES, REPORT_PROGRESS, SET_SUBTITLE_OFFSET, STOP_PLAYBACK } from "$lib/graphql/documents.js";
  import { scheduleSyncWatchState } from "$lib/sync.svelte.js";
  import { request } from "$lib/graphql.svelte.js";
  import { host } from "$lib/host.js";
  import { pickImage, sized } from "$lib/images.js";
  import { closePlayer, isAudioOnly, measured, nextSibling, player, playWork, rememberQuality, restartSession, type Playback, type SessionChange } from "$lib/playback.svelte.js";
  import type { AudioTrack, PlayerEvent, VideoPlayer } from "$lib/player/types.js";
  import { cueAt, parseVtt, type Cue } from "$lib/player/vtt.js";
  import { clearTransport, reportNow, setTransport, type Transport } from "$lib/remote.js";
  import { app, savePlaybackPrefs, sessionOwner } from "$lib/session.svelte.js";
  import { CAPTION_BACKGROUNDS, CAPTION_SIZES, changeSetting, settings, SKIP_STEPS } from "$lib/settings.svelte.js";
  import type { Work } from "$lib/types.js";
  import { poll, toast } from "$lib/ui.svelte.js";
  import { setUserData } from "$lib/watch.svelte.js";
  import { capturedSubtitles, openReport, REPORTABLE, reporting, reportSheet } from "$lib/reports.svelte.js";
  import ReportSheet from "$components/ReportSheet.svelte";
  import Chip from "$components/Chip.svelte";
  import { endsAtNow } from "$lib/clock.svelte.js";
  import Icon from "$components/Icon.svelte";
  import Sheet from "$components/Sheet.svelte";
  import Spinner from "$components/Spinner.svelte";
  import { chip, color, duration, gradient, GUTTER, motion, radius, richMotion, SCREEN, SHEET_PAD, SHEET_WIDTH, theater, toward, type, weight } from "$theme";
  import ChapterRail, { CHAPTER_HEIGHT } from "./ChapterRail.svelte";
  import type { MenuChoice } from "./ChoiceSheet.svelte";
  import QuickMenu, { type QuickChoice } from "./QuickMenu.svelte";
  import PlaybackInfo from "./PlaybackInfo.svelte";
  import SubtitleTiming, { SUBTITLE_TIMING_HEIGHT } from "./SubtitleTiming.svelte";
  import Timeline from "./Timeline.svelte";
  import TransportButton, { TRANSPORT_HEIGHT, transportWidth } from "./TransportButton.svelte";
  import ValueSelector from "./ValueSelector.svelte";
  import { thumbnail } from "./playerScene.js";
  import { progressQueue } from "./progressQueue.js";

  const CHROME_MS = 4000;
  const HEARTBEAT_MS = 15_000;
  const SCRUB_COMMIT_MS = 600;
  const RESTART_COMMIT_MS = 350;
  // Playing without moving for this long, a stream is stuck, and starts again where it
  // was. An encode can be held 45 s for a segment, and its engine retries for longer.
  const STALL_MS = 30_000;
  const ENCODE_STALL_MS = 90_000;
  /** Restarts of a stuck or failed stream before the viewer is told. */
  const RECOVERIES = 3;
  const RECOVER_DELAY_MS = 1000;
  // A run of timing steps is saved once it settles, and a burned track is drawn
  // shifted only by a session started after that.
  const SHIFT_SAVE_MS = 600;
  /** The audio menu's switch, beside the tracks' ids. */
  const BOOST = "dialogue-boost";
  /** The most the playback route's chip may take, from the right edge. */
  const ROUTE_ROOM = 600;
  const BAR_WIDTH = SCREEN.width - GUTTER * 2;
  // Room under the row for the focused button's name.
  const TRANSPORT_Y = SCREEN.height - 84 - TRANSPORT_HEIGHT;
  const TIMELINE_Y = TRANSPORT_Y - 60;
  const TRANSPORT_GAP = 12;
  /** The time beside the skips, as on the web. */
  const CLOCK_WIDTH = 420;
  const ENDS_WIDTH = 460;
  /** A quick menu's bottom edge: over the timeline, clear of the row it opened from. */
  const MENU_BOTTOM = TRANSPORT_Y - 20;
  const THUMB_WIDTH = 384;
  const LIFT = CHAPTER_HEIGHT + 92;
  const SCRIM = 460;
  const CAPTION_PAD = 10;
  const fadeAlpha = { alpha: motion.out };
  const slide = { y: motion.out };
  const tint = { color: motion.fast };
  /** Skip intro: its room from the right edge, height and even inset. */
  const OFFER_ROOM = 640;
  const OFFER_HEIGHT = 68;
  const OFFER_INSET = 28;
  const topScrim = gradient([0x000000cc, 0x00000000], toward.down);
  const bottomScrim = gradient([0x00000000, 0x000000a6, 0x000000eb, 0x000000f2], toward.down, [0, (SCRIM * 0.45) / (SCRIM + LIFT), (SCRIM * 0.8) / (SCRIM + LIFT), 1]);

  type Menu = "audio" | "subtitle" | "timing" | "settings" | "speed" | "fineSpeed" | "skip" | "quality";
  type Progress = "PLAYING" | "PAUSED" | "STOPPED";
  interface Stream {
    source: Playback;
    offset: number;
    position: number;
    engine?: VideoPlayer;
    heartbeat?: ReturnType<typeof setInterval>;
    reports: ReturnType<typeof progressQueue>;
    finished?: Promise<void>;
    ended?: boolean;
    /** Its sound is shaped or filtered for dialogue boost. */
    boost: boolean;
  }

  let root = $state.raw<ElementNode>();
  let controls: ElementNode | undefined;
  let stream: Stream | undefined;
  let changing: Promise<boolean> | undefined;
  let destroyed = false;
  let closing = false;
  let advancing = false;
  let auto = new AutoQuality();
  let autoSkipped = new Set<number>();
  let declinedNext = false;
  let cueIndex = 0;
  let chromeTimer: ReturnType<typeof setTimeout> | undefined;
  let scrubTimer: ReturnType<typeof setTimeout> | undefined;
  let restartTimer: ReturnType<typeof setTimeout> | undefined;
  let shiftTimer: ReturnType<typeof setTimeout> | undefined;
  let unsavedShift: { file: string; index: number; value: number } | null = null;
  let countdownTimer: ReturnType<typeof setInterval> | undefined;
  let recoverTimer: ReturnType<typeof setTimeout> | undefined;
  let recoveries = 0;
  let lastProgress = 0;
  /** The viewer has sought from the seekbar, so OK plays from there. */
  let sought = false;
  /** Paused from the seekbar in view, so the viewer stays on it. */
  let holdBar = false;

  const owner = untrack(sessionOwner);
  const isViewer = () => app.phase === "app" && owner?.() === true;
  const playback = $derived(player.current);
  const edition = $derived(playback?.edition);
  const runtime = $derived((edition?.runtimeMs ?? playback?.work?.runtimeMs ?? 0) / 1000);
  const transcoding = $derived(playback?.route === "TRANSCODE");
  const choice = $derived(playback?.quality ?? ORIGINAL);
  let position = $state(0);
  let length = $state(0);
  let buffered = $state(0);
  let waiting = $state(true);
  let showBuffer = $state(false);
  let paused = $state(false);
  let chrome = $state(true);
  let error = $state("");
  let scrub = $state<number | null>(null);
  let restarting = $state<number | null>(null);
  let seekBubble = $state.raw<SeekBubbleState>({ phase: "idle", label: "" });
  const seekBubbleController = createSeekBubble((state) => { seekBubble = state; }, () => richMotion() ? duration.fast + duration.base : 0);
  let next = $state.raw<Work | null>(null);
  let countdown = $state<number | null>(null);
  let tracks = $state.raw<AudioTrack[]>([]);
  let audioTrack = $state(-1);
  let menu = $state<Menu | null>(null);
  let settingsRow = $state("quality");
  let elapsedWidth = $state(0);
  let info = $state(false);
  let rate = $state(1);
  let controlsFocused = $state(false);
  let chaptersOpen = $state(false);
  let focusedStop = $state.raw<Stop | null>(null);
  let subtitleIndex = $state<number | null>(null);
  /** The viewer's shift of each of this file's subtitle tracks, by index; later when positive. */
  let shifts = $state<Record<number, number>>({});
  /** The subtitles menu's row to focus, when it isn't the track shown. */
  let subtitleRow = $state<string | null>(null);
  let cues = $state.raw<Cue[]>([]);
  let caption = $state("");
  let level = $state.raw<{ height: number; bitrateBps: number } | null>(null);
  let frame = $state.raw<{ width: number; height: number } | null>(null);

  const art = $derived(isAudioOnly(playback?.work) ? pickImage(playback?.work?.images, "poster") : null);
  const backdropArt = $derived(!art ? pickImage(playback?.work?.images, "backdrop") : null);
  const backdrop = $derived(settings.playerBackdrop && backdropArt ? sized(backdropArt, 32, 18) : null);
  const bars = $derived.by(() => {
    if (!frame) return waiting ? [{ x: 0, y: 0, width: SCREEN.width, height: SCREEN.height }] : [];
    const aspect = frame.width / frame.height;
    const screen = SCREEN.width / SCREEN.height;
    if (Math.abs(aspect - screen) < 0.01) return [];
    if (aspect > screen) {
      const height = (SCREEN.height - SCREEN.width / aspect) / 2;
      return [{ x: 0, y: 0, width: SCREEN.width, height }, { x: 0, y: SCREEN.height - height, width: SCREEN.width, height }];
    }
    const width = (SCREEN.width - SCREEN.height * aspect) / 2;
    return [{ x: 0, y: 0, width, height: SCREEN.height }, { x: SCREEN.width - width, y: 0, width, height: SCREEN.height }];
  });

  const realChapters = $derived(edition?.trickplay?.chapterCues?.length ? edition.trickplay.chapterCues : edition?.chapters ?? []);
  const stops = $derived(chapterStops(realChapters, !!edition?.trickplay?.sheets?.length, runtime * 1000));
  const shown = $derived(scrub ?? (focusedStop ? focusedStop.positionMs / 1000 : restarting ?? position));
  const fraction = $derived(length > 0 ? Math.min(1, shown / length) : 0);
  const marks = $derived(length > 0 ? realChapters.filter((stop) => stop.positionMs > 0 && stop.positionMs < length * 1000).map((stop) => stop.positionMs / (length * 1000)) : []);
  const zones = $derived(length > 0 ? (edition?.segments ?? []).filter((segment) => segment.startMs < length * 1000).map((segment) => ({ from: segment.startMs / (length * 1000), to: Math.min(1, segment.endMs / (length * 1000)) })) : []);
  const chapterName = $derived.by(() => {
    let found: Stop | null = null;
    for (const stop of realChapters) if (stop.positionMs <= shown * 1000) found = stop;
    return found?.title ?? "";
  });
  const preview = $derived(scrub != null ? thumbnail(edition?.trickplay, scrub * 1000) : null);
  const thumbHeight = $derived(edition?.trickplay ? THUMB_WIDTH * (edition.trickplay.thumbHeight / edition.trickplay.thumbWidth) : 0);
  const thumbX = $derived(Math.max(GUTTER, Math.min(SCREEN.width - GUTTER - THUMB_WIDTH, GUTTER + BAR_WIDTH * fraction - THUMB_WIDTH / 2)));
  const lift = $derived(chaptersOpen ? -LIFT : 0);
  const offer = $derived(offerAt(edition?.segments, position * 1000, length * 1000, next !== null));
  // AUTO skips a part once a playthrough; one sought back into asks instead.
  const skipMode = (segment: SharedSegment) => skipAction(offer, app.playbackPrefs.skip, () => autoSkipped.has(segment.startMs));
  const skipping = $derived(offer?.kind === "skip" && skipMode(offer.segment) === "ask" ? offer : null);
  const markerCredit = $derived.by(() => {
    const fetch = edition?.segmentFetch;
    const shown = skipping && edition?.segments.find((segment) => segment.startMs === skipping.segment.startMs && segment.kind === skipping.segment.kind);
    return shown?.source === "REMOTE" && fetch?.provider ? `Markers from ${fetch.providerName ?? fetch.provider}` : "";
  });

  const captionSize = $derived(CAPTION_SIZES[settings.captionSize]);
  const captionLine = $derived(Math.round(captionSize * 1.27));
  const captionBox = $derived.by(() => {
    const lines = caption.split("\n");
    const longest = lines.reduce((most, line) => Math.max(most, line.length), 0);
    const limit = SCREEN.width - GUTTER * 2;
    const width = Math.min(limit, longest * captionSize * 0.52 + 48);
    const rows = lines.reduce((total, line) => total + Math.max(1, Math.ceil(line.length * captionSize * 0.52 / (limit - 48))), 0);
    return { width, height: rows * captionLine + CAPTION_PAD * 2 };
  });
  const captionY = $derived(SCREEN.height - captionBox.height - subtitleBottom(subtitlePlace(settings.captionPlace), {
    screen: SCREEN.height,
    picture: frame ? Math.min(SCREEN.height, SCREEN.width * frame.height / frame.width) : SCREEN.height,
    text: captionBox.height,
    line: captionLine + CAPTION_PAD * 2,
    pair: captionLine * 2 + CAPTION_PAD * 2,
    floor: chrome ? 300 : 54,
  }));
  const subtitleUrl = $derived(playback?.burnedSubtitle == null ? playback?.subtitles?.find((item) => item.index === subtitleIndex)?.url : undefined);
  const subtitleShift = $derived(subtitleIndex == null ? 0 : shifts[subtitleIndex] ?? 0);
  const boost = $derived(!!app.playbackPrefs.dialogueBoost);

  function showChrome() {
    chrome = true;
    clearTimeout(chromeTimer);
    chromeTimer = setTimeout(() => {
      if (stream?.engine && !stream.engine.paused() && !error && scrub == null && !menu && !chaptersOpen) hideChrome();
    }, CHROME_MS);
  }

  function hideChrome() {
    clearTimeout(chromeTimer);
    sought = false;
    if (controlsFocused) root?.setFocus();
    controlsFocused = false;
    chrome = false;
  }

  function report(active: Stream, state: Progress): Promise<void> {
    const workId = active.source.workId;
    if (!workId) return Promise.resolve();
    const position = Math.max(0, Math.round(active.position * 1000));
    return active.reports(
      () => request(REPORT_PROGRESS, { id: workId, position, state }, { isCurrent: isViewer }),
      (data) => setUserData(workId, data.reportProgress),
    );
  }

  function finishStream(active = stream): Promise<void> | undefined {
    if (!active) return;
    if (!active.finished) {
      clearInterval(active.heartbeat);
      active.finished = report(active, "STOPPED");
      const id = active.source.workId;
      if (active.ended && id) {
        active.finished = active.reports(() => request(MARK_PLAYED, { id }, { isCurrent: isViewer }), (data) => setUserData(id, data.markPlayed));
      }
      const session = active.source.sessionId ?? active.source.jobId;
      if (session) active.finished = active.reports(() => request(STOP_PLAYBACK, { session }, { isCurrent: isViewer }));
      active.finished = active.finished.then(() => scheduleSyncWatchState(), () => {});
    }
    return active.finished;
  }

  function clearPlaybackTimers() {
    clearTimeout(scrubTimer);
    clearTimeout(restartTimer);
    clearTimeout(recoverTimer);
    cancelCountdown();
  }

  async function finish(): Promise<void> {
    clearPlaybackTimers();
    await changing;
    // The replacement is already committed when restartSession resolves, but its effect may not have run yet.
    await tick();
    await finishStream();
  }

  async function close() {
    if (closing) return;
    closing = true;
    clearPlaybackTimers();
    clearInterval(stream?.heartbeat);
    if (richMotion()) {
      player.veiled = true;
      await new Promise((resolve) => setTimeout(resolve, theater.out.duration));
    }
    // Unmount releases the decoder. The network must not hold the veil up.
    if (destroyed) return;
    closePlayer();
    player.veiled = false;
  }

  async function playNext() {
    if (closing || advancing) return;
    const target = next;
    if (!target) return close();
    advancing = true;
    await finish();
    const played = !destroyed && !closing && await playWork(target, { fromStart: true });
    advancing = false;
    if (!played && !destroyed) await close();
  }

  function startCountdown() {
    countdown = settings.upNextSeconds;
    showChrome();
    if (!menu) {
      closeChapters(false);
      root?.setFocus();
    }
    countdownTimer = setInterval(() => {
      if (paused || waiting || menu) return;
      countdown = (countdown ?? 1) - 1;
      if (countdown <= 0) void playNext();
    }, 1000);
  }

  function cancelCountdown() {
    clearInterval(countdownTimer);
    countdownTimer = undefined;
    countdown = null;
  }

  function openStream(source: Playback) {
    const previous = stream;
    if (!previous || previous.finished || previous.source.mediaFileId !== source.mediaFileId || previous.source.workId !== source.workId) {
      auto = new AutoQuality();
      autoSkipped.clear();
      recoveries = 0;
      sought = false;
      declinedNext = false;
      frame = null;
      subtitleIndex = source.subtitleIndex ?? null;
      void saveShift(false);
      shifts = Object.fromEntries((source.subtitles ?? []).map((track) => [track.index, track.offsetMs]));
      closeChapters(false);
      cancelCountdown();
      clearTimeout(scrubTimer);
      clearTimeout(restartTimer);
      restartTimer = undefined;
      restarting = scrub = null;
      seekBubbleController.reset();
      menu = null;
      root?.setFocus();
      showChrome();
    }
    const active: Stream = {
      source,
      offset: source.route === "TRANSCODE" ? (source.startPositionMs ?? 0) / 1000 : 0,
      position: (source.resumeMs ?? 0) / 1000,
      reports: progressQueue(isViewer),
      boost: !!source.dialogueBoost,
    };
    stream = active;
    position = active.position;
    length = runtime;
    buffered = position;
    error = "";
    waiting = true;
    paused = false;
    level = null;
    caption = "";
    cueIndex = 0;
    tracks = [];
    audioTrack = -1;
    clearTimeout(recoverTimer);
    lastProgress = performance.now();
    auto.settle();
    if (closing) return;
    let disposed = false;
    void host.createPlayer().then((engine) => {
      if (disposed || active.finished || closing) { engine.destroy(); return; }
      active.engine = engine;
      engine.on((event) => { if (!disposed && !closing && !active.finished && player.current === source) updateStream(active, engine, event); });
      return engine.load({
        url: source.url, hls: source.route !== "DIRECT", audioStream: source.audioStream,
        startSeconds: Math.max(0, active.position - active.offset), bandwidthBps: measured.bandwidthBps,
        dialogueBoost: active.boost, encodes: encodes(source),
      });
    }).catch(() => {
      if (!disposed) { error = "This device has no way to play this stream."; waiting = false; restarting = null; }
    });
    return () => {
      disposed = true;
      clearInterval(active.heartbeat);
      const estimate = active.engine?.stats().bandwidthBps;
      if (estimate) measured.bandwidthBps = estimate;
      active.engine?.destroy();
      active.engine = undefined;
    };
  }

  function updateStream(active: Stream, engine: VideoPlayer, event: PlayerEvent) {
    switch (event.type) {
      case "ready":
        length = active.source.route === "TRANSCODE" && runtime ? runtime : active.offset + engine.duration() || runtime;
        engine.setRate(rate);
        break;
      case "playing": {
        holdBar = false;
        const { width, height } = engine.stats();
        if (width && height) frame = { width, height };
        restarting = null;
        auto.resumed();
        waiting = false;
        paused = false;
        clearInterval(active.heartbeat);
        void report(active, "PLAYING");
        reportNow();
        if (chrome) showChrome();
        active.heartbeat = setInterval(() => { if (restarting == null) void report(active, "PLAYING"); }, HEARTBEAT_MS);
        break;
      }
      case "paused":
        if (restarting != null) break;
        paused = true;
        waiting = false;
        clearInterval(active.heartbeat);
        void report(active, "PAUSED");
        reportNow();
        if (!menu && countdown == null && !skipping && !holdBar && activeElement() === root) focusControls();
        else showChrome();
        holdBar = false;
        break;
      case "waiting":
        waiting = true;
        if (restarting == null) auto.stalled();
        reportNow();
        break;
      case "seeking":
        auto.settle();
        break;
      case "level":
        level = { height: event.height, bitrateBps: event.bitrateBps };
        break;
      case "time": {
        if (restarting != null) break;
        const at = active.offset + engine.position();
        if (at !== position) {
          lastProgress = performance.now();
          recoveries = 0;
        }
        position = active.position = at;
        if (!frame && !waiting) {
          const { width, height } = engine.stats();
          if (width && height) frame = { width, height };
        }
        length = active.source.route === "TRANSCODE" && runtime ? runtime : active.offset + engine.duration() || runtime;
        buffered = active.offset + engine.buffered();
        const due = offer;
        if (due?.kind === "skip" && skipMode(due.segment) === "auto") {
          autoSkipped.add(due.segment.startMs);
          seekTo(due.segment.endMs / 1000);
        }
        showCue(active, engine);
        if (offer?.kind !== "next") cancelCountdown();
        else if (!closing && !advancing && !declinedNext && app.playbackPrefs.autoplayNext && countdownTimer == null && !engine.paused()) startCountdown();
        break;
      }
      case "ended":
        if (restarting != null) break;
        active.ended = true;
        position = active.position = length || active.offset + engine.position();
        if (next && !declinedNext && app.playbackPrefs.autoplayNext) void playNext(); else void close();
        break;
      case "tracks":
        tracks = event.tracks;
        audioTrack = event.current;
        break;
      case "error":
        clearInterval(active.heartbeat);
        if (recover(active)) break;
        error = event.message;
        waiting = false;
        restarting = null;
        break;
    }
  }

  $effect(() => {
    const source = playback;
    if (source) return untrack(() => openStream(source));
  });

  /** The server encodes the picture as it's asked for it, and may hold a request until it has. */
  function encodes(source: Playback) {
    return source.route === "TRANSCODE" && !["REMUX", "TRANSCODE_AUDIO"].includes(source.decision?.plan ?? "");
  }

  /**
   * Starts a stuck or failed stream again where it was, in a new session, since the
   * old one may be what failed. False once that has been tried enough.
   */
  function recover(active: Stream): boolean {
    if (recoveries >= RECOVERIES || closing || advancing || active.finished) return false;
    recoveries += 1;
    waiting = true;
    lastProgress = performance.now();
    clearTimeout(recoverTimer);
    recoverTimer = setTimeout(() => {
      if (stream !== active || destroyed) return;
      void changeStream(active.source.burnedSubtitle ?? null, positionMs()).then((changed) => {
        // Still stuck: the watchdog below tries again.
        if (!changed && stream === active && !destroyed) waiting = true;
      });
    }, RECOVER_DELAY_MS * recoveries);
    return true;
  }

  // A network that drops can leave a stream waiting with no error to show for it.
  $effect(() => poll(() => {
    const active = stream;
    const engine = active?.engine;
    const now = performance.now();
    if (!active || !engine || engine.paused() || error || changing || restarting != null || closing || advancing || active.finished) {
      lastProgress = now;
      return;
    }
    if (now - lastProgress < (encodes(active.source) ? ENCODE_STALL_MS : STALL_MS)) return;
    if (!recover(active)) {
      error = "This stream stopped and couldn’t be started again.";
      waiting = false;
    }
  }, 1000));

  const work = $derived(playback?.work);
  $effect(() => {
    next = null;
    if (!work) return;
    let stale = false;
    void nextSibling(work).then((item) => { if (!stale) next = item; });
    return () => { stale = true; };
  });

  $effect(() => {
    const url = subtitleUrl;
    cues = [];
    caption = "";
    cueIndex = 0;
    if (!url) return;
    const abort = new AbortController();
    fetch(url, { signal: abort.signal }).then((response) => {
      if (!response.ok) throw new Error();
      return response.text();
    }).then((text) => {
      if (!abort.signal.aborted) cues = parseVtt(text);
    }).catch(() => { if (!abort.signal.aborted) toast("Those subtitles couldn’t be loaded.", "error"); });
    return () => abort.abort();
  });

  function showCue(active: Stream, engine: VideoPlayer) {
    if (!cues.length) return;
    // Cues are in the title's time, which a linear transcode's stream starts partway into.
    // Shifted later, the words due now are the ones from that long ago.
    const found = cueAt(cues, active.offset + engine.position() - subtitleShift / 1000, cueIndex);
    cueIndex = found.index;
    caption = found.text;
  }

  // A shift shows at once, paused too.
  $effect(() => {
    subtitleShift;
    untrack(() => { if (stream?.engine) showCue(stream, stream.engine); });
  });

  // A burned track's shift comes from the file, from the network: one set on another device since is theirs here too.
  const fileId = $derived(playback?.mediaFileId);
  $effect(() => {
    const id = fileId;
    const editionId = untrack(() => playback?.edition?.id);
    if (!id || !editionId) return;
    let stale = false;
    request(MEDIA_FILES, { edition: editionId, bestFor: null }, { policy: CachePolicy.NetworkOnly, isCurrent: isViewer }).then((data) => {
      if (stale) return;
      // A delivered track's shift came with its session.
      for (const { index, offsetMs } of data.mediaFiles.find((item) => item.id === id)?.subtitleOffsets ?? []) if (!(index in shifts)) shifts[index] = offsetMs;
    }).catch(() => {});
    return () => { stale = true; };
  });

  function setShift(ms: number) {
    const index = subtitleIndex;
    const file = playback?.mediaFileId;
    if (index == null || !file) return;
    const value = clampSubtitleShift(ms);
    if (value === (shifts[index] ?? 0)) return;
    shifts[index] = value;
    unsavedShift = { file, index, value };
    clearTimeout(shiftTimer);
    shiftTimer = setTimeout(() => void saveShift(true), SHIFT_SAVE_MS);
  }

  async function saveShift(restart: boolean) {
    clearTimeout(shiftTimer);
    const unsaved = unsavedShift;
    unsavedShift = null;
    if (!unsaved) return;
    try {
      const data = await request(SET_SUBTITLE_OFFSET, { media: unsaved.file, index: unsaved.index, offset: unsaved.value }, { isCurrent: isViewer });
      // A step taken while this was saving is the one that counts.
      if (!unsavedShift && playback?.mediaFileId === unsaved.file) shifts[unsaved.index] = data.setSubtitleOffset;
    } catch {
      toast("The subtitle timing couldn’t be saved.", "error");
      return;
    }
    if (restart && !destroyed && playback?.mediaFileId === unsaved.file && playback.burnedSubtitle === unsaved.index) void changeStream(unsaved.index, positionMs());
  }

  /** Dialogue boost is the viewer's, on every device: one preference, here as in their settings. */
  function toggleBoost() {
    const before = app.playbackPrefs;
    app.playbackPrefs = { ...before, dialogueBoost: !before.dialogueBoost };
    savePlaybackPrefs({ dialogueBoost: !before.dialogueBoost }).catch((cause) => {
      app.playbackPrefs = before;
      toast(cause instanceof Error ? cause.message : String(cause), "error");
    });
  }

  // A player that shapes the sound switches as it plays where it can; anywhere
  // else, as when the server filters it, a new session starts where this one is.
  $effect(() => {
    const wanted = boost;
    const source = playback;
    untrack(() => {
      const active = stream;
      if (!source || !active || active.source !== source || active.boost === wanted) return;
      if (host.shapesDialogue && active.engine?.setDialogueBoost?.(wanted)) active.boost = wanted;
      else void changeStream(source.burnedSubtitle ?? null, positionMs());
    });
  });

  $effect(() => {
    showBuffer = false;
    if (!waiting || error) return;
    const delay = setTimeout(() => { showBuffer = true; }, 350);
    return () => clearTimeout(delay);
  });

  const transport: Transport = {
    play() { stream?.engine?.play(); showChrome(); },
    pause() { stream?.engine?.pause(); showChrome(); },
    seekTo(seconds) { seekTo(seconds); showChrome(); reportNow(); },
    stop() { void close(); },
    finish,
    state() {
      const workId = playback?.workId;
      if (!workId) return null;
      return { workId, state: waiting ? "BUFFERING" : paused ? "PAUSED" : "PLAYING", positionMs: positionMs(), durationMs: length > 0 ? Math.round(length * 1000) : null };
    },
  };

  onMount(() => { showChrome(); host.keepAwake?.(true); setTransport(transport); });
  onDestroy(() => {
    destroyed = true;
    clearTransport(transport);
    host.keepAwake?.(false);
    if (closing) player.veiled = false;
    clearTimeout(chromeTimer);
    seekBubbleController.reset();
    clearPlaybackTimers();
    void saveShift(false);
    void finishStream();
  });

  function positionMs() { return Math.max(0, Math.round((restarting ?? position) * 1000)); }

  function toggle() {
    const engine = stream?.engine;
    if (engine?.paused()) engine.play();
    else {
      holdBar = chrome && activeElement() === root;
      engine?.pause();
    }
    showChrome();
  }

  function seekTo(seconds: number) {
    const active = stream;
    const engine = active?.engine;
    if (!active || !engine || changing || closing || advancing || active.finished) return;
    const target = Math.max(0, Math.min(length || seconds, seconds));
    const local = target - active.offset;
    const plan = active.source.decision?.plan;
    // Copied video and encodes without a known length only seek where the linear job has produced.
    const wholeTitle = active.source.adaptive || (active.offset === 0 && runtime > 0 && (plan === "TRANSCODE_VIDEO" || plan === "TRANSCODE"));
    clearTimeout(restartTimer);
    if (!transcoding || wholeTitle || (local >= 0 && local <= engine.seekableEnd() + TRANSCODE_REACH)) {
      if (restartTimer !== undefined) { restarting = null; waiting = false; }
      restartTimer = undefined;
      position = active.position = target;
      lastProgress = performance.now();
      engine.seek(Math.max(0, local));
    } else {
      restarting = target;
      waiting = true;
      // A run of skips into the unproduced part of a stream needs only one new session.
      restartTimer = setTimeout(() => {
        restartTimer = undefined;
        void changeStream(active.source.burnedSubtitle ?? null, Math.round(target * 1000));
      }, RESTART_COMMIT_MS);
    }
  }

  function countSkip(seconds: number) {
    seekBubbleController.add(seconds);
    showChrome();
  }

  function skipBy(seconds: number) {
    seekTo((restarting ?? position) + seconds);
    countSkip(seconds);
  }

  const heldSeek = createHeldSeek();

  // A held key walks the scrub head without making the decoder seek at every step.
  function nudge(direction: 1 | -1, repeat: boolean) {
    showChrome();
    if (changing || closing || advancing) return true;
    const step = heldSeek(direction, repeat, performance.now(), settings.skipStep);
    if (!step) return true;
    countSkip(step);
    sought = true;
    scrub = Math.max(0, Math.min(length || Infinity, (scrub ?? restarting ?? position) + step));
    clearTimeout(scrubTimer);
    scrubTimer = setTimeout(() => {
      const target = scrub;
      scrub = null;
      if (target != null) seekTo(target);
      showChrome();
    }, SCRUB_COMMIT_MS);
    return true;
  }

  function onBack() {
    if (chaptersOpen) closeChapters();
    else if (scrub != null) { clearTimeout(scrubTimer); scrub = null; sought = false; showChrome(); }
    else if (countdown != null) { declinedNext = true; cancelCountdown(); }
    else if (info) info = false;
    else if (chrome && !error && !paused && controlsFocused) hideChrome();
    else void close();
    return true;
  }

  function focusControls() {
    showChrome();
    if (controls && !controls.destroyed) controls.setFocus();
    else void tick().then(() => {
      if (!destroyed && !closing && !menu) controls?.setFocus();
    });
  }

  function closeChapters(refocus = true) {
    chaptersOpen = false;
    focusedStop = null;
    if (refocus) focusControls();
  }

  function goUp() {
    if (chaptersOpen) closeChapters();
    else if (controlsFocused) { root?.setFocus(); showChrome(); }
    else if (chrome) hideChrome();
    else showChrome();
    return true;
  }

  function goDown() {
    if (!chaptersOpen) {
      if (!controlsFocused) focusControls();
      else if (stops.length) chaptersOpen = true;
      showChrome();
    }
    return true;
  }

  function chooseStop(stop: Stop) {
    closeChapters(false);
    root?.setFocus();
    seekTo(stop.positionMs / 1000);
    showChrome();
  }

  function onEnter(event?: KeyboardEvent) {
    if (event?.repeat) return true;
    // OK after seeking plays from there, as other TV players do, rather than pausing.
    if (scrub != null) {
      clearTimeout(scrubTimer);
      seekTo(scrub);
      scrub = null;
      resume();
    } else if (skipping) seekTo(skipping.segment.endMs / 1000);
    else if (countdown != null) void playNext();
    else if (!chrome) focusControls();
    else if (sought) resume();
    else toggle();
    return true;
  }

  function resume() {
    stream?.engine?.play();
    hideChrome();
  }

  function mediaKey(event: KeyboardEvent, key?: string) {
    switch (key) {
      case "Menu": if (!event.repeat && !menu) openMenu("settings"); return true;
      case "PlayPause": case "MediaPlayPause": if (!event.repeat) toggle(); return true;
      case "Play": case "MediaPlay": transport.play(); return true;
      case "Pause": case "MediaPause": transport.pause(); return true;
      case "Stop": case "MediaStop": menu = null; void close(); return true;
      case "FastForward": case "MediaFastForward": return nudge(1, event.repeat);
      case "Rewind": case "MediaRewind": return nudge(-1, event.repeat);
      case "MediaTrackNext": if (next && !event.repeat) void playNext(); return true;
      default: return false;
    }
  }

  async function changeStream(burned: number | null, at: number, change?: SessionChange, message?: string) {
    if (changing || closing || advancing || stream?.finished) return false;
    clearTimeout(restartTimer);
    restartTimer = undefined;
    restarting = at / 1000;
    waiting = true;
    reportNow();
    const pending = restartSession(burned, at, change);
    changing = pending;
    const changed = await pending;
    changing = undefined;
    if (destroyed) return false;
    if (changed) {
      if (message) toast(message);
    } else {
      restarting = null;
      waiting = false;
      reportNow();
    }
    return changed;
  }

  const stepName = $derived(playback?.adaptive && level ? playback.qualities?.find((quality) => quality.height === level?.height)?.label ?? `${level.height}p` : null);
  const pinnedBitrate = $derived(choice.kind === "pinned" ? choice.bitrateBps : null);
  const pinnedLabel = $derived(playback?.qualities?.find((quality) => quality.bitrateBps === pinnedBitrate)?.label);
  const routeLabel = $derived.by(() => {
    if (playback?.route === "OPTIMIZED") return "Optimized";
    if (!transcoding || ["REMUX", "TRANSCODE_AUDIO"].includes(playback?.decision?.plan ?? "")) return choice.kind === "auto" ? "Auto · original" : "Direct";
    if (playback?.adaptive) return stepName ? `Auto · ${stepName}` : "Auto";
    return pinnedLabel || "Transcoding";
  });
  const qualityInfo = $derived.by(() => {
    const name = choice.kind === "auto" ? "Auto" : choice.kind === "original" ? "Original" : "Pinned";
    const step = stepName ?? pinnedLabel;
    return step ? `${name} · ${step}${level?.bitrateBps ? ` at ${megabits(level.bitrateBps)}` : ""}` : name;
  });

  // The engine adapts inside a ladder; Auto decides when to leave or return to the original.
  $effect(() => {
    if (choice.kind !== "auto") return;
    return poll(() => {
      const engine = stream?.engine;
      const current = playback;
      if (!current || !engine || engine.paused() || changing || restarting != null || closing || advancing) return;
      if (!current.adaptive && !current.leftOriginal && auto.struggling()) {
        auto.leftOriginal();
        void changeStream(current.burnedSubtitle ?? null, positionMs(), { leftOriginal: true }, "Lowered the quality to keep up with your connection");
      } else if (current.adaptive && current.leftOriginal && auto.recovered(engine.stats().bandwidthBps, current.decision?.source?.bitrateBps)) {
        void changeStream(current.burnedSubtitle ?? null, positionMs(), { leftOriginal: false }, "Back to the original quality");
      }
    }, 1000);
  });

  const audioOptions = $derived(tracks.length > 1 ? tracks.map((track) => ({ value: String(track.id), label: track.label })) : audioChoices(playback?.audioStreams));
  /** The picture's options, right to left from the edge, as on the web. */
  const options = $derived([
    "settings",
    ...(playback?.subtitleTracks?.length ? ["subtitle"] : []),
    "audio",
    ...(stops.length ? ["chapters"] : []),
  ]);
  const transportSpacer = $derived.by(() => {
    const playing = 2 + (next ? 1 : 0);
    const buttons = playing + options.length;
    return Math.max(0, BAR_WIDTH - transportWidth(true) - buttons * transportWidth(false) - CLOCK_WIDTH - (buttons + 1) * TRANSPORT_GAP);
  });
  /** The centre of an option's button, for its menu to open over. */
  const optionCentre = (option: string) => {
    const index = Math.max(0, options.indexOf(option));
    return GUTTER + BAR_WIDTH - transportWidth(false) / 2 - index * (transportWidth(false) + TRANSPORT_GAP);
  };
  const canPickQuality = $derived((playback?.qualities?.length ?? 0) > 0);
  const qualityOptions: MenuChoice[] = $derived([
    { value: "original", label: "Original", hint: [frameLabel(playback?.decision?.source?.width, playback?.decision?.source?.height), megabits(playback?.decision?.source?.bitrateBps)].filter(Boolean).join(" · ") },
    { value: "auto", label: "Auto", hint: "Adapts to your connection" },
    ...(playback?.qualities ?? []).map((quality) => ({ value: encodeChoice({ kind: "pinned", bitrateBps: quality.bitrateBps }), label: quality.label, hint: megabits(quality.bitrateBps) })),
  ]);
  const settingsOptions: QuickChoice[] = $derived([
    ...(canPickQuality ? [{ value: "quality", label: "Quality", icon: "sliders-horizontal", hint: qualityOptions.find((item) => item.value === encodeChoice(choice))?.label, more: true, on: false }] : []),
    { value: "speed", label: "Speed", icon: "gauge", hint: rate === 1 ? "Normal" : speedLabel(rate), more: true, on: false },
    { value: "skip", label: "Skip by", icon: "clock-counter-clockwise", hint: `${settings.skipStep} seconds`, more: true, on: false },
    { value: "info", label: "Playback info", icon: "info", on: info },
    ...(backdropArt ? [{ value: "backdrop", label: "Blurred background", icon: "image", on: settings.playerBackdrop }] : []),
    ...(reporting.allowed && REPORTABLE.includes(playback?.work?.kind ?? "") ? [{ value: "report", label: "Report a problem", icon: "flag", on: false }] : []),
  ]);
  const subtitleValue = $derived(subtitleIndex == null ? "off" : String(subtitleIndex));
  const subtitleOptions: QuickChoice[] = $derived([
    ...subtitleChoices(playback?.subtitleTracks).map((item) => ({ ...item, on: item.value === subtitleValue })),
    ...(subtitleIndex != null ? [{ value: "timing", label: "Timing", icon: "timer", hint: subtitleTiming(subtitleShift), more: true, on: false }] : []),
  ]);
  const menus = $derived({
    audio: {
      title: "Audio",
      choices: [
        ...(audioOptions.length > 1 ? audioOptions : []),
        { value: BOOST, label: "Dialogue boost", icon: "user-sound", hint: "Clearer speech", on: boost },
      ],
      value: String(tracks.length > 1 ? audioTrack : playback?.audioStream ?? 0),
    },
    subtitle: { title: "Subtitles", choices: subtitleOptions, value: subtitleRow ?? subtitleValue },
    timing: { title: "Timing", choices: [], value: "" },
    settings: { title: "Settings", choices: settingsOptions, value: settingsRow },
    quality: { title: "Quality", choices: qualityOptions, value: encodeChoice(choice) },
    skip: { title: "Skip by", choices: SKIP_STEPS.map((value) => ({ value: String(value), label: `${value} seconds` })), value: String(settings.skipStep) },
    speed: {
      title: "Speed",
      choices: [
        ...[...SPEED_PRESETS, ...(SPEED_PRESETS.includes(rate) ? [] : [rate])].sort((a, b) => a - b)
          .map((value) => ({ value: String(value), label: value === 1 ? "Normal" : speedLabel(value) })),
        { value: "fine", label: "Fine-tune", hint: "In 0.05× steps", more: true, on: false },
      ],
      value: String(rate),
    },
  });

  function openMenu(view: Menu) {
    if (closing) return;
    menu = view;
    subtitleRow = null;
    showChrome();
  }

  function dismissMenu() {
    if (menu === "fineSpeed") menu = "speed";
    else if (menu === "timing") menu = "subtitle";
    else if (menu === "quality" || menu === "speed" || menu === "skip") menu = "settings";
    else closeMenu();
  }

  /** Report what's playing, with where the viewer is and how it's being played. */
  function reportProblem() {
    const current = playback;
    if (!current?.work) { closeMenu(); return; }
    menu = null;
    stream?.engine?.pause();
    const audio = audioOptions.find((option) => option.value === String(tracks.length > 1 ? audioTrack : current.audioStream ?? 0))?.label ?? null;
    const subtitles = capturedSubtitles(subtitleIndex, subtitleChoices(current.subtitleTracks));
    openReport({
      work: current.work,
      editionId: current.edition?.id,
      mediaFileId: current.mediaFileId,
      playback: { positionMs: positionMs(), audio, subtitles, plan: (current.decision?.plan ?? null) as never, reasons: current.decision?.reasons.map((reason) => reason.code) ?? [] },
    });
  }

  function setSpeed(value: number) {
    rate = clampSpeed(value);
    stream?.engine?.setRate(rate);
  }

  function closeMenu() {
    menu = null;
    showChrome();
  }

  function pickOption(value: string) {
    switch (menu) {
      case "audio":
        if (value === BOOST) toggleBoost();
        else if (tracks.length > 1) stream?.engine?.setAudioTrack(Number(value));
        else void changeStream(playback?.burnedSubtitle ?? null, positionMs(), { audioStream: Number(value) });
        break;
      case "subtitle": {
        if (value === "timing") { menu = "timing"; subtitleRow = value; return; }
        const index = value === "off" ? null : Number(value);
        const needsBurn = index != null && (isImageSubtitle(playback?.subtitleTracks?.[index]) || !playback?.subtitles?.some((item) => item.index === index));
        if (needsBurn || playback?.burnedSubtitle != null) {
          void changeStream(needsBurn ? index : null, positionMs()).then((changed) => { if (changed) subtitleIndex = index; });
        } else subtitleIndex = index;
        break;
      }
      case "quality": {
        const picked = decodeChoice(value);
        rememberQuality(picked);
        if (!sameChoice(picked, choice)) void changeStream(playback?.burnedSubtitle ?? null, positionMs(), { quality: picked });
        break;
      }
      case "skip": changeSetting("skipStep", Number(value)); break;
      case "speed":
        if (value === "fine") { menu = "fineSpeed"; return; }
        setSpeed(Number(value));
        break;
      case "settings":
        settingsRow = value;
        if (value === "quality" || value === "speed" || value === "skip") { menu = value; return; }
        if (value === "backdrop") changeSetting("playerBackdrop", !settings.playerBackdrop);
        if (value === "info") info = !info;
        if (value === "report") { reportProblem(); return; }
        break;
    }
    closeMenu();
  }
</script>

<FocusScope
  bind:ref={root} width={SCREEN.width} height={SCREEN.height} zIndex={120} onDismiss={onBack}
  {onEnter} onLeft={(event) => nudge(-1, event.repeat)} onRight={(event) => nudge(1, event.repeat)}
  onUp={goUp} onDown={goDown} onKeyPress={mediaKey}
>
  {#if backdrop}
    {#each bars as bar}
      <view x={bar.x} y={bar.y} width={bar.width} height={bar.height} clipping skipFocus>
        <view x={-bar.x} y={-bar.y} width={SCREEN.width} height={SCREEN.height} src={backdrop} alpha={0.25} />
      </view>
    {/each}
  {/if}

  {#if art}
    <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
    <view src={sized(art, 640, 640)} x={(SCREEN.width - 640) / 2} y={120} width={640} height={640} borderRadius={radius.l} skipFocus />
  {/if}

  <view
    width={SCREEN.width} height={SCREEN.height}
    in:fade={{ duration: richMotion() ? theater.controlsIn.duration : 0, delay: richMotion() ? theater.controlsAfter : 0, easing: quintOut }}
  >
    <view width={SCREEN.width} height={SCREEN.height} alpha={chrome ? 1 : 0} transition={richMotion() ? fadeAlpha : undefined}>
      <BakedGradient width={SCREEN.width} height={240} linearGradient={topScrim} />
      <BakedGradient y={SCREEN.height - SCRIM + lift} width={SCREEN.width} height={SCRIM + LIFT} linearGradient={bottomScrim} transition={richMotion() ? slide : undefined} />
      <text x={GUTTER} y={52} width={1400} contain="width" maxLines={1} fontSize={type.title} fontWeight={weight.bold}>{playback?.title ?? ""}</text>
      <text x={GUTTER} y={108} fontSize={type.caption} color={color.text2}>{playback?.subtitle ?? ""}</text>
      <!-- Right-aligned, so the chip keeps its own width. -->
      <view x={SCREEN.width - GUTTER - ROUTE_ROOM} y={61} width={ROUTE_ROOM} height={chip.regular.line + 2 * chip.regular.insetY} display="flex" justifyContent="flexEnd" flexBoundary="fixed" skipFocus>
        <Chip label={routeLabel} size="regular" solid maxWidth={ROUTE_ROOM} />
      </view>

      <view y={lift} width={SCREEN.width} height={SCREEN.height} transition={richMotion() ? slide : undefined}>
        <text x={SCREEN.width / 2 - 500} y={TIMELINE_Y - 24} width={1000} contain="width" textAlign="center" maxLines={1} fontSize={type.caption} color={color.text2}>{chapterName}</text>
        <!-- When it would end, from where the playhead or the scrub head is, at this speed. -->
        <text x={GUTTER + BAR_WIDTH - ENDS_WIDTH} y={TIMELINE_Y - 24} width={ENDS_WIDTH} contain="width" textAlign="right" maxLines={1} fontSize={type.caption} color={color.text2}>{length > 0 ? endsAtNow((length - shown) * 1000, rate) : ""}</text>
        <Timeline
          x={GUTTER} y={TIMELINE_Y} width={BAR_WIDTH} played={fraction}
          buffered={length > 0 ? Math.min(1, buffered / length) : 0} {marks} {zones}
          active={!controlsFocused && !chaptersOpen && !menu} {seekBubble}
        />
        {#if preview}
          <view x={thumbX} y={TIMELINE_Y - 50 - thumbHeight} width={THUMB_WIDTH} height={thumbHeight} borderRadius={radius.s} texture={preview} skipFocus />
        {/if}

        {#if chrome}
          <view x={GUTTER} y={TRANSPORT_Y} width={BAR_WIDTH} height={TRANSPORT_HEIGHT} onLeft={() => true} onRight={() => true}>
            <Row
              ref={(node) => { controls = node; }} width={BAR_WIDTH} height={TRANSPORT_HEIGHT} gap={TRANSPORT_GAP} scroll="none"
              onFocusChanged={(has) => { controlsFocused = has; if (has) { sought = false; showChrome(); } }}
              onLeft={() => { showChrome(); }} onRight={() => { showChrome(); }}
            >
              <TransportButton id="transport-play" primary icon={paused ? "play" : "pause"} label={paused ? "Play" : "Pause"} onPress={toggle} />
              <TransportButton id="transport-back" icon={`seek-back-${settings.skipStep}`} label="Back" announce={`Back ${settings.skipStep} seconds`}
                onPress={() => skipBy(-settings.skipStep)} />
              <TransportButton id="transport-forward" icon={`seek-forward-${settings.skipStep}`} label="Forward" announce={`Forward ${settings.skipStep} seconds`}
                onPress={() => skipBy(settings.skipStep)} />
              {#if next}
                <TransportButton icon="skip-forward" label="Next" onPress={() => void playNext()} />
              {/if}
              <!-- Where it's at beside the skips, its length dimmed, as on the web. -->
              <view width={CLOCK_WIDTH} height={TRANSPORT_HEIGHT} skipFocus>
                <text x={12} height={TRANSPORT_HEIGHT} lineHeight={TRANSPORT_HEIGHT} fontSize={type.caption} fontWeight={weight.semibold}
                  onEvent={{ loaded: (_node, event) => { if (event?.type === "text") elapsedWidth = Math.ceil(event.dimensions.w); } }}>{timecode(shown * 1000)}</text>
                <text x={12 + elapsedWidth} height={TRANSPORT_HEIGHT} lineHeight={TRANSPORT_HEIGHT} fontSize={type.caption} color={color.text3}>{` / ${timecode(length * 1000)}`}</text>
              </view>
              <!-- Playing on the left, the picture's options on the right, as on the web. -->
              <view width={transportSpacer} height={TRANSPORT_HEIGHT} skipFocus />
              {#if stops.length}
                <TransportButton icon="stack" label={realChapters.length ? "Chapters" : "Scenes"} on={chaptersOpen}
                  onPress={() => { chaptersOpen = true; showChrome(); }} />
              {/if}
              <TransportButton icon={audioOptions.length > 1 ? "translate" : "user-sound"} label="Audio" on={boost} open={menu === "audio"} onPress={() => openMenu("audio")} />
              {#if playback?.subtitleTracks?.length}
                <TransportButton icon={subtitleIndex != null ? "subtitles-fill" : "subtitles"} label="Subtitles" on={subtitleIndex != null} open={menu === "subtitle" || menu === "timing"} onPress={() => openMenu("subtitle")} />
              {/if}
              <TransportButton icon="gear" label="Settings" open={menu === "settings" || menu === "quality" || menu === "skip" || menu === "speed" || menu === "fineSpeed"} onPress={() => openMenu("settings")} />
            </Row>
          </view>
        {/if}
        {#if stops.length}
          {#if chaptersOpen}
            <ChapterRail
              x={GUTTER} y={SCREEN.height} width={BAR_WIDTH} {stops} scenes={!realChapters.length}
              trick={edition?.trickplay} playhead={position} takeFocus
              onFocused={(stop) => { focusedStop = stop; }} onChosen={chooseStop}
            />
          {/if}
        {/if}
      </view>
    </view>

    {#if caption && !chaptersOpen}
      <view
        x={(SCREEN.width - captionBox.width) / 2} y={captionY} width={captionBox.width} height={captionBox.height}
        borderRadius={radius.s} color={CAPTION_BACKGROUNDS[settings.captionBackground]} transition={richMotion() ? slide : undefined} skipFocus
      >
        <text y={CAPTION_PAD} width={captionBox.width} contain="width" textAlign="center" lineHeight={captionLine} fontSize={captionSize} fontWeight={weight.semibold}>{caption}</text>
      </view>
    {/if}
    {#if showBuffer && !error}
      <Spinner x={SCREEN.width / 2 - 36} y={SCREEN.height / 2 - 36} size={72} />
    {/if}
    {#if error}
      <view x={SCREEN.width / 2 - 460} y={SCREEN.height / 2 - 120} width={920} height={240} borderRadius={radius.l} color={0x16181ef2} skipFocus>
        <view x={432} y={32} width={56} height={56}><Icon name="warning-circle" size={56} color={color.danger} /></view>
        <text y={104} width={920} contain="width" textAlign="center" fontSize={type.lead} fontWeight={weight.semibold}>{error}</text>
        <text y={164} width={920} contain="width" textAlign="center" fontSize={type.caption} color={color.text2}>Press Back to return.</text>
      </view>
    {/if}

    <!-- Neither offer depends on the transport being visible. -->
    {#if skipping}
      {@const lit = !controlsFocused && !chaptersOpen}
      <!-- Right-aligned, so the flex row sizes itself to its label and pads both sides alike. -->
      <view
        x={SCREEN.width - GUTTER - OFFER_ROOM} y={(chrome ? TIMELINE_Y - 120 : SCREEN.height - 150) + lift} width={OFFER_ROOM} height={OFFER_HEIGHT}
        display="flex" justifyContent="flexEnd" flexBoundary="fixed" transition={richMotion() ? slide : undefined} skipFocus
      >
        <view height={OFFER_HEIGHT} display="flex" flexDirection="row" alignItems="center" padding={OFFER_INSET} gap={14}
          borderRadius={radius.m} color={lit ? color.light : 0x141418d9} border={lit ? undefined : { width: 2, color: color.lineStrong }}
          transition={richMotion() ? tint : undefined}>
          <Icon name="skip-forward" size={28} color={lit ? color.lightInk : color.text} />
          <text height={OFFER_HEIGHT} lineHeight={OFFER_HEIGHT} maxLines={1} fontSize={type.body} fontWeight={weight.semibold} color={lit ? color.lightInk : color.text}>{skipping.label}</text>
        </view>
        {#if markerCredit}
          <text flexItem={false} y={OFFER_HEIGHT + 12} width={OFFER_ROOM} contain="width" maxLines={1} textAlign="right" fontSize={20} color={color.text3}>{markerCredit}</text>
        {/if}
      </view>
    {/if}
    {#if countdown != null && next}
      {@const thumb = pickImage(next.images, "thumb")}
      <view x={SCREEN.width - GUTTER - 720} y={SCREEN.height - 480} width={720} height={190} borderRadius={radius.l} color={0x0c0e12f2} border={{ width: 2, color: color.lineStrong }} skipFocus>
        <view x={20} y={20} width={266} height={150} borderRadius={radius.m} color={color.surface3} src={thumb ? sized(thumb, 266, 150) : undefined} />
        <text x={306} y={24} fontSize={22} fontWeight={weight.semibold} color={color.accent}>Up next in {countdown}</text>
        <text x={306} y={60} width={390} contain="width" maxLines={2} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold}>{next.title}</text>
        <text x={306} y={138} width={390} contain="width" maxLines={1} fontSize={22} color={color.text3}>OK plays it · Back keeps watching</text>
      </view>
    {/if}
    {#if info && playback}
      <PlaybackInfo
        x={GUTTER} y={160} {playback} quality={qualityInfo}
        stats={() => stream?.engine?.stats() ?? null}
        buffered={() => { const engine = stream?.engine; return engine ? engine.buffered() - engine.position() : 0; }}
      />
    {/if}
  </view>

  {#if reportSheet.target}
    {#key reportSheet.target}
      <ReportSheet target={reportSheet.target} portalled={false} />
    {/key}
  {/if}
  {#if menu === "fineSpeed"}
    <Sheet title="Speed" portalled={false} page="speed" onDismiss={dismissMenu} onKeyPress={mediaKey}
      fallbackFocus={() => controls && !controls.destroyed ? controls : root}>
      <ValueSelector width={SHEET_WIDTH - 2 * SHEET_PAD} value={rate} format={speedLabel} caption="Speed" hint="Left or Right for 0.05× · hold to go faster"
        presets={SPEED_PRESETS} presetLabel={speedLabel} chosen={SPEED_PRESETS.includes(rate) ? rate : null} onPreset={setSpeed}
        stepper={SPEED_STEPPER} onStep={setSpeed} reset={{ value: SPEED_DEFAULT, label: "Reset to 1×" }} />
    </Sheet>
  {:else if menu}
    {@const open = menus[menu]}
    <!-- Opened over its button, as the web's menus are; Quality and Skip by are pages of Settings. -->
    <QuickMenu
      anchor={optionCentre(menu === "audio" ? menu : menu === "subtitle" || menu === "timing" ? "subtitle" : "settings")} bottom={MENU_BOTTOM + lift} maxHeight={MENU_BOTTOM - 180} gutter={GUTTER}
      title={open.title} choices={open.choices} value={open.value} back={menu === "quality" || menu === "skip" || menu === "speed" || menu === "timing" ? dismissMenu : undefined}
      body={menu === "timing" ? { height: SUBTITLE_TIMING_HEIGHT, content: timingPage } : undefined}
      onPick={pickOption} onDismiss={dismissMenu} onKeyPress={mediaKey}
      fallbackFocus={() => controls && !controls.destroyed ? controls : root} />
  {/if}
</FocusScope>

{#snippet timingPage(width: number)}
  <SubtitleTiming {width} shift={subtitleShift} onShift={setShift} />
{/snippet}
