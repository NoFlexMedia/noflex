<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { onMount, tick, untrack } from "svelte";
  import { goto, pushState } from "$app/navigation";
  import { page } from "$app/state";
  import Check from "phosphor-svelte/lib/Check";
  import Info from "phosphor-svelte/lib/Info";
  import SpeakerHigh from "phosphor-svelte/lib/SpeakerHigh";
  import SpeakerLow from "phosphor-svelte/lib/SpeakerLow";
  import SpeakerSlash from "phosphor-svelte/lib/SpeakerSlash";
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ArrowsInSimple from "phosphor-svelte/lib/ArrowsInSimple";
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import CornersIn from "phosphor-svelte/lib/CornersIn";
  import CornersOut from "phosphor-svelte/lib/CornersOut";
  import DeviceRotate from "phosphor-svelte/lib/DeviceRotate";
  import Flag from "phosphor-svelte/lib/Flag";
  import Gear from "phosphor-svelte/lib/Gear";
  import ImageSquare from "phosphor-svelte/lib/ImageSquare";
  import Pause from "phosphor-svelte/lib/Pause";
  import PictureInPicture from "phosphor-svelte/lib/PictureInPicture";
  import Play from "phosphor-svelte/lib/Play";
  import SkipForward from "phosphor-svelte/lib/SkipForward";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import Stack from "phosphor-svelte/lib/Stack";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Minus from "phosphor-svelte/lib/Minus";
  import Plus from "phosphor-svelte/lib/Plus";
  import Subtitles from "phosphor-svelte/lib/Subtitles";
  import Timer from "phosphor-svelte/lib/Timer";
  import Translate from "phosphor-svelte/lib/Translate";
  import UserSound from "phosphor-svelte/lib/UserSound";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import X from "phosphor-svelte/lib/X";
  import { DropdownMenu, Slider } from "bits-ui";
  import { siAirplayvideo } from "simple-icons";
  import { ControlWatchRoomStore, MarkPlayedStore, MediaFilesStore, ReportProgressStore, SetSubtitleOffsetStore, StopPlaybackStore, WatchRoomEventsStore, WatchRoomStore } from "$houdini";
  import { reportOnExit, webUrl } from "$lib/api.js";
  import { chapterStops, clampSubtitleShift, createSeekBubble, PLAN_LABELS, SUBTITLE_PLACES, SUBTITLE_STEP_MS, subtitleBottom, subtitlePlace, subtitleTiming, TRANSCODE_REACH } from "$player";
  import { codecName, endsAt, languageName, levelName, profileName, timecode } from "$format";
  import { audioChoices, subtitleLabel } from "$tracks";
  import { DialogueBoost } from "$lib/dialogueBoost.js";
  import { hlsOptions } from "$lib/hls.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { request, writeUserData } from "$lib/graphql.js";
  import { onReconnect } from "$lib/live.js";
  import { boostOnServer, canMinimize, closePlayer, measured, miniPlayer, nextSibling, player, playWork, rememberQuality, restartSession, setDialogueBoost, setMiniPlayer, stopSession } from "$lib/playback.svelte.js";
  import { STEP_REPEAT_MS } from "$listening";
  import { AutoQuality, frameLabel, megabits, sameChoice } from "$quality";
  import { offerAt, skipAction } from "$segments";
  import { reportSoon } from "$lib/receiver.svelte.js";
  import { openReport } from "$lib/reports.svelte.js";
  import { servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { transport } from "$lib/transport.svelte.js";
  import { canReport } from "$lib/workActions.svelte.js";
  import { motionMs, poll, prefersReducedMotion, toast } from "$lib/ui.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import PlayerDetails from "$components/PlayerDetails.svelte";
  import ReportDialog from "$components/reports/ReportDialog.svelte";
  import SkipIcon from "$components/SkipIcon.svelte";
  import SubtitleSearch from "$components/SubtitleSearch.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import Tip from "$components/ui/Tip.svelte";

  let { playback } = $props();

  let root = $state();
  /** The picture's box: the whole player, or the top of the page on a phone held upright. */
  let stage = $state();
  let video = $state();
  let hls = null;
  let alternate = null;
  // Only prepared versions offer these: a transcode carries one track.
  let audioTracks = $state([]);
  let audioTrack = $state(-1);
  /** The file's own audio streams; any other than what's playing comes in a new session. */
  let audioStreams = $state([]);
  let current = $state(0);
  let duration = $state(0);
  let buffered = $state(0);
  let paused = $state(true);
  let waiting = $state(true);
  let volume = $state(readVolume());
  let muted = $state(false);
  let fullscreen = $state(false);
  // Safari alone: the picker is the system's, and says when something is there to play on.
  const canAirPlay = typeof window !== "undefined" && "WebKitPlaybackTargetAvailabilityEvent" in window;
  let airplay = $state({ available: false, active: false });
  let chromeVisible = $state(true);
  let error = $state("");
  let flash = $state(null);
  let hover = $state(null);
  let scrubbing = $state(false);
  let next = $state(null);
  let countdown = $state(null);
  let subtitleIndex = $state(null);
  /** Index burned into the picture; text tracks otherwise draw in `.cues`. */
  let burned = $state(null);
  /** The showing track's active cues. The browser's own box sits at the bottom of the whole element, bars and all. */
  let cues = $state([]);
  let subtitleAt = $state(readSubtitleAt());
  /** The system's window draws the track itself. */
  let pip = $state(false);
  let frame = $state(null);
  let boxWidth = $state(0);
  let boxHeight = $state(0);
  let cueHeight = $state(0);
  let footer = $state();
  let footerHeight = $state(0);
  let subtitleTracks = $state([]);
  let searchingSubtitles = $state(false);
  let infoOpen = $state(false);
  // Quality is a page within Settings, opened in place: a submenu beside it has
  // nowhere to go on a phone.
  let settingsOpen = $state(false);
  let settingsPage = $state("main");
  let settingsMoved = $state(false);
  let settingsBody = $state();
  $effect(() => { if (!settingsOpen) { settingsPage = "main"; settingsMoved = false; } });
  async function showSettings(page) {
    settingsPage = page;
    settingsMoved = true;
    await tick();
    // The focused item left with its page, so keys carry on from the row that leads back or the current choice.
    const into = page === "main" ? settingsBody?.querySelector("[data-opens]") : settingsBody?.querySelector("[data-current]") ?? settingsBody?.querySelector("[role=menuitem]");
    into?.focus();
  }
  // Right opens Quality and Left comes back, as they would a submenu beside it.
  function settingsKeys(event) {
    if (settingsPage === "quality" && event.key === "ArrowLeft") showSettings("main");
    else if (settingsPage === "main" && event.key === "ArrowRight" && event.target.closest?.("[data-opens]")) showSettings("quality");
    else return;
    event.preventDefault();
  }
  // Timing is a page of Subtitles in the same way.
  let subtitlesOpen = $state(false);
  let subtitlesPage = $state("main");
  let subtitlesMoved = $state(false);
  let subtitlesBody = $state();
  $effect(() => { if (!subtitlesOpen) { subtitlesPage = "main"; subtitlesMoved = false; } });
  async function showSubtitles(page) {
    subtitlesPage = page;
    subtitlesMoved = true;
    await tick();
    (subtitlesBody?.querySelector(page === "main" ? "[data-opens]" : "[data-current]"))?.focus();
  }
  function subtitlesKeys(event) {
    if (subtitlesPage === "timing" && event.key === "ArrowLeft") showSubtitles("main");
    else if (subtitlesPage === "main" && event.key === "ArrowRight" && event.target.closest?.("[data-opens]")) showSubtitles("timing");
    else return;
    event.preventDefault();
  }
  let stats = $state(null);
  let idleTimer, heartbeat, countdownTimer, restartTimer;
  let finalized = false;
  let suppressRoomEcho = false;
  /** Source position (s) a restarted transcode is coming up at; null otherwise. */
  let restarting = $state(null);
  /** The ladder step hls.js is playing, when there's a ladder. */
  let level = $state(null);
  let switching = $state(false);

  let mini = $derived(player.mini);

  // ---- a phone held upright: a page, with the picture at the top -----------
  // Touch, upright and narrow is a phone: tablets and desktop windows keep the full screen.
  const PORTRAIT = "(hover: none) and (pointer: coarse) and (orientation: portrait) and (max-width: 599px)";
  let portrait = $state(false);
  $effect(() => {
    const query = matchMedia(PORTRAIT);
    const update = () => (portrait = query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  });
  // Held upright by the rotation lock, fullscreen is still the page.
  let rotationLocked = $state(false);
  let pageMode = $derived(portrait && !mini && (!fullscreen || rotationLocked));
  // Chrome on Android locks the rotation only in fullscreen; Safari on an iPhone has
  // no fullscreen for a page, nor a lock, so it isn't offered there.
  const canLockRotation = typeof document !== "undefined" && document.fullscreenEnabled && typeof screen.orientation?.lock === "function" && matchMedia("(hover: none) and (pointer: coarse)").matches;
  let rotationRefused = $state(false);
  async function toggleRotationLock() {
    if (rotationLocked) { unlockRotation(); return; }
    const entered = !document.fullscreenElement;
    try {
      if (entered) await root.requestFullscreen();
      await screen.orientation.lock(screen.orientation.type.startsWith("portrait") ? "portrait" : "landscape");
      rotationLocked = true;
    } catch {
      rotationRefused = true;
      if (entered && document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      toast("This browser can’t hold the rotation", "error");
    }
  }
  function unlockRotation() {
    try { screen.orientation?.unlock?.(); } catch { /* nothing held */ }
    rotationLocked = false;
  }
  /** Upright, the fullscreen button turns the picture sideways where the browser can. */
  async function goLandscape() {
    try {
      if (!document.fullscreenElement) await root.requestFullscreen();
    } catch { toast("Fullscreen isn’t available here", "error"); return; }
    rotationLocked = false;
    await screen.orientation?.lock?.("landscape").catch(() => {});
  }

  let edition = $derived(playback.edition);
  let trick = $derived(edition?.trickplay);
  let chapters = $derived(edition?.trickplay?.chapterCues?.length ? edition.trickplay.chapterCues : edition?.chapters ?? []);
  let speed = $state(1);
  // While paused the end slips later as time passes, so the estimate follows
  // the clock as well as the position.
  let clock = $state(Date.now());
  $effect(() => {
    const tick = setInterval(() => (clock = Date.now()), 15_000);
    return () => clearInterval(tick);
  });
  let ends = $derived.by(() => {
    clock;
    return !duration ? "" : endsAt((duration - current) * 1000, Date.now(), speed);
  });
  let isGuest = $derived(playback.room && !playback.room.isHost);
  // A transcode's time zero is `startPositionMs` into the source; everything
  // the viewer sees (timeline, chapters, intro, reports, room sync) is in
  // source time, i.e. `offset + video.currentTime`.
  let transcoding = $derived(playback.route === "TRANSCODE");
  let offset = $derived(transcoding ? (playback.startPositionMs ?? 0) / 1000 : 0);
  let segments = $derived(edition?.segments ?? []);
  // Skip what's playing, or play what's next once the credits run to the end.
  let offer = $derived(offerAt(segments, current * 1000, duration * 1000, next != null));
  // Each kind skips itself, shows its button or neither, as the viewer set it
  // in Playback preferences. What skipped itself does so once a playback:
  // seeking back into it plays it, with the button.
  let autoSkipped = new Set();
  let skipNow = $derived(isGuest ? null : skipAction(offer, app.playbackPrefs.skip, (segment) => autoSkipped.has(segment.startMs)));
  // Whose markers these are, when a provider's: credited beside the button by the
  // name and homepage it had when it answered, which outlive the plugin.
  let markerCredit = $derived(offer?.kind === "skip" && offer.segment.source === "REMOTE" && edition?.segmentFetch?.provider ? { name: edition.segmentFetch.providerName ?? edition.segmentFetch.provider, url: edition.segmentFetch.providerUrl ?? null } : null);
  // Skip buttons, Left and Right, and double taps all move by this much.
  const SKIP_STEPS = [5, 10, 15, 30];
  let skipStep = $state(readSkipStep());
  // The title's art, blurred, where the picture leaves bars; off for pure black.
  let backdrop = $state(readBackdrop());
  let sessionId = $derived(playback.sessionId);
  let choice = $derived(playback.quality ?? { kind: "original" });
  // One per title, so leaving the original holds across the sessions Auto opens.
  let auto = $derived.by(() => { playback.mediaFileId; return new AutoQuality(); });
  let stepName = $derived(level ? playback.qualities?.find((q) => q.height === level.height)?.label ?? `${level.height}p` : null);
  let routeLabel = $derived(
    playback.route === "OPTIMIZED" ? "Optimized"
    // A remux, or a transcode of the audio alone, still shows the original picture.
    : playback.route !== "TRANSCODE" || ["REMUX", "TRANSCODE_AUDIO"].includes(playback.decision?.plan) ? (choice.kind === "auto" ? "Auto · original" : "Direct")
    : playback.adaptive ? `Auto${stepName ? ` · ${stepName}` : ""}`
    : playback.qualities?.find((q) => choice.kind === "pinned" && q.bitrateBps === choice.bitrateBps)?.label ?? "Transcoding",
  );
  let delivered = $derived(playback.subtitles ?? []);
  // Tracks without an out-of-band rendition can only be burned in; ASS
  // can be either, since WebVTT drops its styling.
  let burnable = $derived(subtitleTracks.filter((track) => !delivered.some((item) => item.index === track.index) || /^(ass|ssa)$/.test(track.codec)));

  function readVolume() {
    try { const value = Number(localStorage.getItem("noflex.volume")); return Number.isFinite(value) && value > 0 ? Math.min(1, value) : 1; } catch { return 1; }
  }
  $effect(() => { try { localStorage.setItem("noflex.volume", String(volume)); } catch { /* storage unavailable */ } });
  function readSkipStep() {
    try { const value = Number(localStorage.getItem("noflex.skipStep")); return SKIP_STEPS.includes(value) ? value : 10; } catch { return 10; }
  }
  $effect(() => { try { localStorage.setItem("noflex.skipStep", String(skipStep)); } catch { /* storage unavailable */ } });
  function readBackdrop() {
    try { return localStorage.getItem("noflex.playerBackdrop") !== "0"; } catch { return true; }
  }
  $effect(() => { try { localStorage.setItem("noflex.playerBackdrop", backdrop ? "1" : "0"); } catch { /* storage unavailable */ } });
  function readSubtitleAt() {
    try { return subtitlePlace(localStorage.getItem("noflex.subtitlePlace")); } catch { return subtitlePlace(null); }
  }
  $effect(() => { try { localStorage.setItem("noflex.subtitlePlace", subtitleAt); } catch { /* storage unavailable */ } });
  $effect(() => { if (edition?.id) untrack(() => autoSkipped.clear()); });
  $effect(() => { if (video) { video.volume = volume; video.muted = muted; } });

  const mediaTime = () => restarting ?? offset + (Number.isFinite(video?.currentTime) ? video.currentTime : 0);
  const positionMs = () => Math.max(0, Math.round(mediaTime() * 1000));

  // The growing HLS duration would make the timeline creep; the runtime is the real length.
  function timeline() {
    const own = Number.isFinite(video?.duration) ? video.duration : 0;
    if (!transcoding) return own;
    const runtime = (edition?.runtimeMs ?? playback.work?.runtimeMs ?? 0) / 1000;
    return runtime || offset + own;
  }

  async function report(state) {
    if (!playback.workId || restarting != null) return;
    const workId = playback.workId;
    try {
      const data = await request(new ReportProgressStore(), { id: workId, position: positionMs(), state });
      writeUserData(workId, data.reportProgress);
    } catch { /* best effort */ }
  }

  // ---- stream lifecycle -------------------------------------------------
  $effect(() => {
    const url = playback.url;
    if (!video || !url) return;
    // Web Audio can't give an element back once it has its sound, and hears a
    // file the element fetches from another origin as silence.
    if (foreign && untrack(() => shaper)) { untrack(releaseSound); return; }
    finalized = false;
    error = "";
    waiting = true;
    level = null;
    untrack(() => auto.settle());
    let disposed = false;
    // Prefer hls.js wherever MSE exists: it retries playlists the transcoder
    // hasn't finished writing, which native HLS (Safari, newer Chrome) won't.
    const native = video.canPlayType("application/vnd.apple.mpegurl");
    if (playback.route !== "DIRECT") {
      import("hls.js").then(({ default: Hls }) => {
        if (disposed) return;
        if (!Hls.isSupported()) {
          if (native) { video.src = url; video.play().catch(() => {}); }
          else error = "Adaptive streaming isn’t supported in this browser.";
          return;
        }
        // A linear transcode's playlist grows as it encodes, which hls.js would take for a
        // live stream and join at the edge; its time zero is the offset, so this is where to start.
        const start = Math.max(0, (playback.resumeMs ?? 0) / 1000 - offset);
        hls = new Hls(hlsOptions(start));
        hls.loadSource(url);
        hls.attachMedia(video);
        // AirPlay sends the target to fetch the stream itself, and Safari offers that for a
        // stream played through MSE only when the playlist sits beside it.
        if (canAirPlay) {
          alternate = document.createElement("source");
          alternate.src = url;
          alternate.type = "application/x-mpegURL";
          video.append(alternate);
          video.disableRemotePlayback = false;
        }
        hls.on(Hls.Events.MANIFEST_PARSED, () => video.play().catch(() => {}));
        let chosen = playback.audioStream;
        hls.on(Hls.Events.AUDIO_TRACKS_UPDATED, (_event, data) => {
          audioTracks = data.audioTracks.map((track) => ({ id: track.id, label: languageName(track.lang) || track.name }));
          // A prepared version lists every stream, in the source's order.
          if (chosen != null && chosen < data.audioTracks.length) hls.audioTrack = chosen;
          chosen = null;
        });
        hls.on(Hls.Events.AUDIO_TRACK_SWITCHED, (_event, data) => { audioTrack = data.id; });
        hls.on(Hls.Events.LEVEL_SWITCHED, (_event, data) => {
          const switched = hls?.levels?.[data.level];
          level = switched && hls.levels.length > 1 ? { height: switched.height, bitrate: switched.bitrate } : null;
        });
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          if (data.type === Hls.ErrorTypes.NETWORK_ERROR) hls.startLoad();
          else if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hls.recoverMediaError();
          else { error = "This stream couldn’t be played."; hls.destroy(); hls = null; }
        });
      }).catch(() => { if (!disposed) error = "Adaptive streaming isn’t available."; });
    } else {
      video.src = url;
      video.play().catch(() => {});
    }
    return () => {
      disposed = true;
      if (hls?.bandwidthEstimate) measured.bandwidthBps = hls.bandwidthEstimate;
      hls?.destroy();
      hls = null;
      alternate?.remove();
      alternate = null;
      audioTracks = [];
      audioTrack = -1;
      video?.removeAttribute("src");
      video?.load();
    };
  });

  // A new title starts on what was chosen for it; restarts of this one keep
  // what's been chosen since. A restart hands the player a new `playback`, so
  // the file is compared by value.
  let fileId = $derived(playback.mediaFileId);
  $effect(() => {
    fileId;
    untrack(() => {
      subtitleIndex = playback.subtitleIndex ?? null;
      burned = playback.burnedSubtitle ?? null;
      saveShift(false);
      shifts = Object.fromEntries((playback.subtitles ?? []).map((track) => [track.index, track.offsetMs]));
    });
  });

  // Burn-in choices come from the media file: sidecars and muxed text tracks alike.
  $effect(() => {
    const id = fileId;
    if (!id || !edition) return;
    // From the network, as a shift set on another device since is theirs here too.
    request(new MediaFilesStore(), { edition: edition.id }).then((data) => {
      const file = data.mediaFiles.find((item) => item.id === id);
      subtitleTracks = (file?.subtitleTracks ?? []).map((track, index) => ({ ...track, index }));
      audioStreams = file?.probe?.audio ?? [];
      // A delivered track's shift came with the session.
      for (const { index, offsetMs } of file?.subtitleOffsets ?? []) if (!(index in shifts)) shifts[index] = offsetMs;
    }).catch(() => {});
  });

  $effect(() => {
    if (!playback.work) return;
    let stale = false;
    nextSibling(playback.work).then((item) => { if (!stale) next = item; });
    return () => { stale = true; };
  });

  async function finish() {
    if (finalized) return;
    finalized = true;
    clearInterval(heartbeat);
    await report("STOPPED");
    await stopSession(sessionId);
  }

  async function close() {
    if (closing) return;
    closing = true;
    if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
    const leaving = player.current;
    const finished = finish();
    await lightsUp();
    await finished;
    if (player.current === leaving) { closePlayer(); return; }
    // Another title started while the lights came up: it takes the screen as any start does.
    closing = false;
    if (video) { video.volume = volume; video.muted = muted; }
    theater = prefersReducedMotion() ? null : "down";
  }

  // ---- theater: the page dims as playback starts and comes back as it ends
  /** "down" while the page dims and the picture fades in from black, "up" for the reverse. */
  let theater = $state(prefersReducedMotion() ? null : "down");
  let curtain = $state();
  let closing = false;
  let resizing = false;

  /** The picture and sound fade to black, then the page fades back in. */
  async function lightsUp() {
    if (prefersReducedMotion()) return;
    theater = "up";
    await tick();
    fadeOutSound(parseFloat(getComputedStyle(root).getPropertyValue("--theater-out")) || 240);
    // Small, the page never dimmed: the card fades and that's all.
    const last = mini ? root : curtain;
    await Promise.all(last.getAnimations().map((animation) => animation.finished)).catch(() => {});
  }
  function fadeOutSound(ms) {
    if (!video) return;
    const from = video.volume;
    const start = performance.now();
    const step = (now) => {
      const done = Math.min(1, (now - start) / ms);
      if (closing) video.volume = from * (1 - done);
      if (closing && done < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }
  // A title started from the page while one plays small takes the screen as a fresh start does.
  let wasMini = player.mini;
  $effect(() => {
    const small = mini;
    untrack(() => {
      if (wasMini && !small && !resizing && !prefersReducedMotion()) theater = "down";
      wasMini = small;
    });
  });

  async function playNext() {
    const target = next;
    cancelCountdown();
    if (!target) return close();
    await finish();
    await playWork(target, { fromStart: true, keepSize: mini });
  }
  /** Another episode from the page under the picture, from where the viewer left it. */
  async function playEpisode(episode) {
    cancelCountdown();
    await finish();
    await playWork(episode);
  }

  // At full size the player owns a history entry, so browser back leaves it
  // instead of moving the page underneath. The id tells this entry from one an
  // earlier player left behind, which forward can land on and a new entry can
  // sit on top of. Small, it owns none: back is the pages' own again.
  let entry = $state(0);
  $effect(() => {
    if (mini) return;
    untrack(() => { entry = Date.now(); pushState("", { player: entry }); });
  });
  onMount(() => () => { if (entry && page.state.player === entry) history.back(); });
  $effect(() => { if (!mini && entry && page.state.player !== entry) untrack(() => (canMinimize() ? resize(true) : close())); });

  /** Back, Escape and the back arrow: keep playing small when that's on, otherwise close. */
  async function leave() {
    if (!canMinimize()) return close();
    const owned = page.state.player === entry;
    await resize(true);
    if (owned) history.back();
  }

  /**
   * A title or person opened from under the picture. The player gives up its
   * history entry first, as Back would, so Back from there returns to the page
   * beneath: replacing the entry instead leaves that page a shallow state to
   * SvelteKit, which wouldn't render it again.
   */
  async function openFromDetails(href) {
    if (canMinimize()) await resize(true);
    if (page.state.player === entry) {
      const popped = new Promise((resolve) => addEventListener("popstate", resolve, { once: true }));
      history.back();
      await popped;
    }
    await goto(href);
  }

  async function resize(small) {
    if (small === player.mini) return;
    if (small) {
      if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
      cancelCountdown();
      infoOpen = false;
      stripOpen = false;
      searchingSubtitles = false;
    }
    // The mini player's own morph carries it; a curtain mid-dim would be caught in its snapshot.
    if (theater === "down") theater = null;
    resizing = true;
    const apply = async () => { player.mini = small; await tick(); };
    if (document.startViewTransition && !prefersReducedMotion()) await document.startViewTransition(apply).updateCallbackDone.catch(() => {});
    else await apply();
    resizing = false;
    if (small) root?.blur();
    else root?.focus();
  }

  // ---- mini player: drag it anywhere, resize from the corner facing the window's middle
  const PLACE_KEY = "noflex.miniPlayer.place";
  let place = $state(readPlace());
  let shift = $state(null);
  let gesture = null;
  let miniHovered = $state(false);
  let miniRevealed = $state(false);
  let miniRevealTimer;
  let revealingTap = false;
  $effect(() => {
    if (!mini) return;
    const dismissOutside = (event) => {
      if (!event.composedPath().includes(root)) dismissMini();
    };
    const kinds = ["pointerdown", "scroll"];
    for (const kind of kinds) window.addEventListener(kind, dismissOutside, { capture: true, passive: true });
    return () => {
      for (const kind of kinds) window.removeEventListener(kind, dismissOutside, { capture: true });
      dismissMini();
      revealingTap = false;
      gesture = shift = null;
    };
  });
  function dismissMini() {
    clearTimeout(miniRevealTimer);
    miniHovered = miniRevealed = false;
  }
  function revealMini() {
    miniRevealed = true;
    clearTimeout(miniRevealTimer);
    miniRevealTimer = setTimeout(() => (miniRevealed = false), 2600);
  }
  function readPlace() {
    try {
      const saved = JSON.parse(localStorage.getItem(PLACE_KEY) ?? "null");
      if (/^[tb][lr]$/.test(saved?.corner) && Number.isFinite(saved?.width)) {
        return { x: 0, y: 0, ...saved };
      }
    } catch { /* unreadable: the default */ }
    // Held by its nearest corner, `x` and `y` in from that corner's edges.
    return { corner: "br", width: 400, x: 0, y: 0 };
  }
  $effect(() => { try { localStorage.setItem(PLACE_KEY, JSON.stringify(place)); } catch { /* storage unavailable */ } });
  // Matches the card's CSS clamp: a phone (below the sidebar's breakpoint) allows a smaller card.
  const clampWidth = (width) => Math.round(Math.max(innerWidth < 760 ? 160 : 240, Math.min(width, 720, innerWidth * 0.6)));

  function miniDown(event) {
    if (event.button !== 0 || gesture) return;
    revealingTap = false;
    if (event.pointerType === "touch" && miniRevealed) revealMini();
    const button = event.target.closest(".mini-btn");
    const fromExpand = button?.classList.contains("expand");
    if (button && !fromExpand) return;
    const kind = event.target.closest(".grip") ? "resize" : "move";
    gesture = { kind, fromExpand, id: event.pointerId, x: event.clientX, y: event.clientY, width: root.offsetWidth, moved: false };
    // Keep the native click on the button; a drag transfers capture to the card.
    (fromExpand ? button : event.currentTarget).setPointerCapture(event.pointerId);
  }
  function miniMove(event) {
    if (!gesture && event.pointerType !== "touch") miniHovered = true;
    if (gesture?.id !== event.pointerId) return;
    const dx = event.clientX - gesture.x;
    const dy = event.clientY - gesture.y;
    if (!gesture.moved && Math.hypot(dx, dy) < 6) return;
    if (!gesture.moved && gesture.fromExpand) event.currentTarget.setPointerCapture(event.pointerId);
    gesture.moved = true;
    if (gesture.kind === "resize") {
      // Away from the anchored corner grows it, along whichever axis moved further.
      const across = place.corner[1] === "r" ? -dx : dx;
      const down = ((place.corner[0] === "b" ? -dy : dy) * 16) / 9;
      place.width = clampWidth(gesture.width + (Math.abs(across) > Math.abs(down) ? across : down));
    }
    else shift = { x: dx, y: dy };
  }
  function miniUp(event) {
    if (gesture?.id !== event.pointerId) return;
    const done = gesture;
    gesture = null;
    if (!done.moved) {
      if (done.kind === "resize" || done.fromExpand) return;
      if (event.pointerType === "touch" && !miniRevealed) {
        revealingTap = true;
        revealMini();
      } else resize(false);
      return;
    }
    if (done.kind === "move") settle();
  }
  function miniCancel(event) {
    if (gesture?.id !== event.pointerId) return;
    gesture = null;
    shift = null;
  }
  function miniClick(event) {
    // Touch can send its click to a button that only appeared on pointerup.
    if ((!revealingTap && !gesture) || !event.detail) return;
    revealingTap = false;
    event.stopPropagation();
  }
  // Let go anywhere, and it stays there, held by its nearest corner so a
  // narrower window keeps it near the same edges. Close to an edge, it sits
  // against it; the CSS keeps it inside the window.
  async function settle() {
    const before = root.getBoundingClientRect();
    const vertical = before.top + before.height / 2 < innerHeight / 2 ? "t" : "b";
    const horizontal = before.left + before.width / 2 < innerWidth / 2 ? "l" : "r";
    Object.assign(place, { corner: vertical + horizontal, x: 0, y: 0 });
    shift = null;
    await tick();
    // Against the corner, to measure in from.
    const home = root.getBoundingClientRect();
    const inset = (d) => (d < 24 ? 0 : Math.round(d));
    place.x = inset(horizontal === "l" ? before.left - home.left : home.right - before.right);
    place.y = inset(vertical === "t" ? before.top - home.top : home.bottom - before.bottom);
    await tick();
    if (prefersReducedMotion()) return;
    const after = root.getBoundingClientRect();
    const easing = getComputedStyle(root).getPropertyValue("--ease-spring").trim() || "ease-out";
    root.animate([{ translate: `${before.left - after.left}px ${before.top - after.top}px` }, { translate: "0 0" }], { duration: 520, easing });
  }

  function pageExit(event) {
    if (event.persisted || finalized) return;
    if (playback.workId) reportOnExit(new ReportProgressStore(), { id: playback.workId, position: positionMs(), state: "STOPPED" });
    if (sessionId) reportOnExit(new StopPlaybackStore(), { session: sessionId });
  }

  // ---- media events -------------------------------------------------------
  function onLoaded() {
    duration = timeline();
    // A transcode already starts at the resume point; direct play seeks to it.
    const resume = (playback.resumeMs ?? 0) / 1000 - offset;
    if (resume > 1 && video.currentTime < 1) video.currentTime = resume;
  }
  function onTime() {
    if (restarting != null) return;
    if (!scrubbing) current = mediaTime();
    if (video.buffered.length) buffered = offset + video.buffered.end(video.buffered.length - 1);
    if (app.playbackPrefs.autoplayNext && offer?.kind === "next" && countdown == null && !countdownTimer && !video.paused && !mini) startCountdown();
    if (skipNow === "auto" && offer?.kind === "skip") {
      autoSkipped.add(offer.segment.startMs);
      skipSegment();
    }
  }
  function onPlaying() {
    restarting = null;
    auto.resumed();
    waiting = false; paused = false;
    clearInterval(heartbeat);
    reportSoon();
    report("PLAYING");
    heartbeat = setInterval(() => report("PLAYING"), 15_000);
    roomSend("PLAY");
  }
  function onPause() {
    if (restarting != null) return;
    paused = true;
    clearInterval(heartbeat);
    reportSoon();
    if (!finalized && !video.ended) report("PAUSED");
    showChrome();
    if (!video.ended) roomSend("PAUSE");
  }
  function onEnded() {
    // The server infers completion from progress, but only with a known runtime.
    if (playback.workId) {
      const workId = playback.workId;
      request(new MarkPlayedStore(), { id: workId }).then((data) => writeUserData(workId, data.markPlayed)).catch(() => {});
    }
    next && app.playbackPrefs.autoplayNext ? playNext() : close();
  }

  // ---- controls -----------------------------------------------------------
  /** `feedback` is false where the control pressed already shows the change. */
  function toggle(feedback = true) {
    if (!video || isGuest) return;
    if (video.paused) video.play().catch(() => {}); else video.pause();
    if (feedback) pulse(video.paused ? Pause : Play);
  }
  function seekTo(seconds) {
    if (!video || isGuest) return;
    seekMedia(seconds);
  }
  // Within what the transcoder has produced (plus a little it will reach
  // soon) a seek is native; before the offset or far beyond, a new session
  // starting at the target beats waiting for ffmpeg to get there.
  function seekMedia(seconds) {
    const target = Math.max(0, Math.min(duration || seconds, seconds));
    current = target;
    const local = target - offset;
    const produced = video.seekable.length ? video.seekable.end(video.seekable.length - 1) : Number.isFinite(video.duration) ? video.duration : 0;
    if (!transcoding || (local >= 0 && local <= produced + TRANSCODE_REACH)) {
      clearTimeout(restartTimer);
      if (restarting == null) video.currentTime = local;
      else restartAt(target);
      return;
    }
    restartAt(target);
  }
  // Debounced so a run of skips or a drag opens one session, not several.
  function restartAt(target) {
    restarting = target;
    waiting = true;
    clearTimeout(restartTimer);
    restartTimer = setTimeout(async () => {
      clearInterval(heartbeat);
      if (!(await restartSession(burned, Math.round(target * 1000)))) { restarting = null; waiting = false; }
    }, 350);
  }
  /** The viewer's own skips, which the seek bubble counts; a seek from anywhere else goes through `seekTo`. */
  function skip(seconds, feedback = true) {
    if (!video || isGuest) return;
    seekTo(mediaTime() + seconds);
    seekBubble.add(seconds);
    // The scrubber has to be up for the bubble to be seen; the idle timer outlasts the run.
    showChrome();
    if (feedback) pulse(seconds > 0 ? ArrowClockwise : ArrowCounterClockwise);
  }
  /** `side` puts it over the half that was tapped (-1 left, 1 right); `label` names what changed. */
  function pulse(icon, side = 0, label = null) { flash = { icon, key: Date.now(), side, label }; }

  // ---- the seek bubble ------------------------------------------------------
  // The label's fade (--t-fast) and then the pill's shrink (--t).
  const SETTLE_MS = 140 + 240;
  /** @type {import("$player").SeekBubbleState} */
  let bubble = $state.raw({ phase: "idle", label: "" });
  const seekBubble = createSeekBubble((state) => (bubble = state), () => motionMs(SETTLE_MS));
  let labelWidth = $state(0);
  const bubbleWork = $derived(playback.workId);
  const bubbleFile = $derived(playback.mediaFileId);
  // A replacement stream for the same file shouldn't cut a run short.
  $effect(() => { bubbleWork; bubbleFile; seekBubble.reset(); });
  function skipSegment() {
    if (offer?.kind !== "skip") return;
    seekTo(offer.segment.endMs / 1000);
    pulse(SkipForward);
  }

  async function toggleFullscreen() {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await root.requestFullscreen();
    } catch { toast("Fullscreen isn’t available here", "error"); }
  }
  async function togglePip() {
    try {
      if (document.pictureInPictureElement) await document.exitPictureInPicture();
      else await video.requestPictureInPicture();
    } catch { toast("Picture-in-picture isn’t available here", "error"); }
  }

  function showChrome() {
    chromeVisible = true;
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => { if (!video?.paused && !scrubbing && !stripOpen) chromeVisible = false; }, 2600);
  }
  function hideChrome() {
    clearTimeout(idleTimer);
    chromeVisible = false;
  }

  // ---- the picture: click, tap, double tap ----------------------------------
  // A mouse click plays or pauses, as on every desktop player. A tap shows or
  // hides the controls instead, and a second tap on the same half soon after
  // skips; each further tap there adds another step, as long as they keep coming.
  const TAP_GAP = 300;
  let pointerKind = "mouse";
  let taps = null;
  function surfaceClick(event) {
    if (pointerKind !== "touch") return toggle();
    const rect = stage.getBoundingClientRect();
    const side = event.clientX - rect.left < rect.width / 2 ? -1 : 1;
    const streak = taps && taps.side === side && event.timeStamp - taps.at < (taps.total ? 2 * TAP_GAP : TAP_GAP);
    if (!streak || isGuest) {
      taps = { side, at: event.timeStamp, total: 0 };
      if (chromeVisible) hideChrome(); else showChrome();
      return;
    }
    // The streak's first tap was for skipping, not for the controls, which the skip brings up for the bubble.
    taps.at = event.timeStamp;
    taps.total += skipStep;
    skip(side * skipStep, false);
    pulse(side < 0 ? ArrowCounterClockwise : ArrowClockwise, side);
  }
  function rootPointerMove(event) {
    if (event.pointerType !== "touch") showChrome();
  }
  // Touching a control keeps the controls up for as long again.
  function rootPointerUp(event) {
    if (event.pointerType === "touch" && event.target !== video && chromeVisible) showChrome();
  }

  function startCountdown() {
    countdown = 10;
    countdownTimer = setInterval(() => {
      countdown -= 1;
      if (countdown <= 0) playNext();
    }, 1000);
  }
  function cancelCountdown() { clearInterval(countdownTimer); countdownTimer = null; countdown = null; }

  // A downloaded subtitle joins the file's tracks; the session lists it for
  // delivery only once restarted.
  // A session lists its subtitle tracks when it starts, so a downloaded one needs a new session.
  async function useDownloadedSubtitle(index, tracks) {
    subtitleTracks = tracks.map((track, i) => ({ ...track, index: i }));
    subtitleIndex = index;
    burned = null;
    await finish();
    await restartSession(null, positionMs());
  }

  // A session carries one of the file's audio streams unless it's a prepared
  // version listing them all, which hls.js switches in place.
  let audioOptions = $derived(
    audioTracks.length > 1
      ? audioTracks.map((track) => ({ value: track.id, label: track.label, hint: undefined }))
      : !isGuest ? audioChoices(audioStreams).map((choice) => ({ ...choice, value: Number(choice.value) })) : [],
  );
  let audioPlaying = $derived(audioTracks.length > 1 ? audioTrack : playback.audioStream ?? Math.max(0, audioStreams.findIndex((stream) => stream.default)));

  function chooseAudio(value) {
    if (audioTracks.length > 1) { if (hls) hls.audioTrack = value; return; }
    if (value !== audioPlaying) changeStream({ audioStream: value });
  }

  async function chooseSubtitle(index, burn = false) {
    subtitleIndex = index;
    // Native tracks switch in place; entering or leaving burn-in needs a
    // new session.
    if (!burn && burned == null) return;
    burned = burn ? index : null;
    await finish();
    await restartSession(burned, positionMs());
  }

  $effect(() => {
    const showing = burned == null ? subtitleIndex : null;
    const native = pip;
    if (!video || !delivered) return;
    let chosen = null;
    const active = () => { cues = chosen && !native ? [...(chosen.activeCues ?? [])] : []; };
    const apply = () => {
      for (const element of video.querySelectorAll("track")) {
        const on = Number(element.dataset.index) === showing;
        // Hidden still loads the track and reports its cues.
        const mode = on ? (native ? "showing" : "hidden") : "disabled";
        if (element.track.mode !== mode) element.track.mode = mode;
        if (on && element.track !== chosen) {
          chosen?.removeEventListener("cuechange", active);
          chosen = element.track;
          chosen.addEventListener("cuechange", active);
        }
      }
      active();
    };
    apply();
    // Attaching a stream runs the browser's own track selection, which can
    // turn on tracks nobody asked for.
    const tracks = video.textTracks;
    tracks.addEventListener("change", apply);
    return () => {
      tracks.removeEventListener("change", apply);
      chosen?.removeEventListener("cuechange", active);
      cues = [];
    };
  });

  // ---- subtitle timing ------------------------------------------------------
  /** The viewer's shift of each of this file's subtitle tracks, by index; later when positive. */
  let shifts = $state({});
  let showingSubtitle = $derived(burned ?? subtitleIndex);
  let subtitleShift = $derived(showingSubtitle == null ? 0 : shifts[showingSubtitle] ?? 0);
  // A run of steps is saved once it settles, and a burned track is only drawn
  // shifted by a session started after that.
  const SHIFT_SAVE_MS = 600;
  let shiftTimer;
  let unsavedShift = null;
  /** `announce`: name the new shift over the picture, for a key that has no menu open. */
  function setShift(ms, announce = false) {
    const index = showingSubtitle;
    const file = playback.mediaFileId;
    if (index == null || !file) return;
    const value = clampSubtitleShift(ms);
    if (announce) pulse(Subtitles, 0, subtitleTiming(value));
    if (value === (shifts[index] ?? 0)) return;
    shifts[index] = value;
    unsavedShift = { file, index, value };
    clearTimeout(shiftTimer);
    shiftTimer = setTimeout(() => saveShift(true), SHIFT_SAVE_MS);
  }
  function nudgeShift(direction) {
    if (showingSubtitle == null) pulse(Subtitles, 0, "Subtitles are off");
    else setShift(subtitleShift + direction * SUBTITLE_STEP_MS, true);
  }
  // The timing page's Earlier and Later repeat while held; a key's own repeat does that for keys.
  let holdTimer;
  let heldStep = false;
  function holdShift(event, direction) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    heldStep = true;
    setShift(subtitleShift + direction * SUBTITLE_STEP_MS);
    clearTimeout(holdTimer);
    const again = () => { setShift(subtitleShift + direction * SUBTITLE_STEP_MS); holdTimer = setTimeout(again, STEP_REPEAT_MS); };
    holdTimer = setTimeout(again, 400);
  }
  const releaseShift = () => clearTimeout(holdTimer);
  /** A press by pointer stepped on its way down; the select it ends in doesn't step again. */
  function selectShift(direction) {
    if (heldStep) heldStep = false;
    else setShift(subtitleShift + direction * SUBTITLE_STEP_MS);
  }
  async function saveShift(restart) {
    clearTimeout(shiftTimer);
    const unsaved = unsavedShift;
    unsavedShift = null;
    if (!unsaved) return;
    try {
      const data = await request(new SetSubtitleOffsetStore(), { media: unsaved.file, index: unsaved.index, offset: unsaved.value });
      // A step taken while this was saving is the one that counts.
      if (!unsavedShift && playback.mediaFileId === unsaved.file) shifts[unsaved.index] = data.setSubtitleOffset;
    } catch {
      toast("The subtitle timing couldn’t be saved", "error");
      return;
    }
    if (restart) reburn = { file: unsaved.file, index: unsaved.index };
  }
  /** A burned track whose saved shift a new session draws, once no other restart is under way to carry the old one. */
  let reburn = $state(null);
  $effect(() => {
    if (!reburn || switching || restarting != null) return;
    const { file, index } = reburn;
    reburn = null;
    untrack(() => { if (burned === index && playback.mediaFileId === file) changeStream({}); });
  });

  // A text track's cues move by the shift themselves, so its active cues, and
  // picture-in-picture's own drawing, follow it with nothing fetched again.
  const cueShift = new WeakMap();
  $effect(() => {
    const wanted = $state.snapshot(shifts);
    if (!video) return;
    const sync = (element) => {
      // A track still loading has cues yet to arrive; its load shifts them all.
      if (element.readyState !== HTMLTrackElement.LOADED || !element.track.cues) return;
      const to = wanted[element.dataset.index] ?? 0;
      const by = (to - (cueShift.get(element.track) ?? 0)) / 1000;
      if (!by) return;
      for (const cue of element.track.cues) { cue.startTime += by; cue.endTime += by; }
      cueShift.set(element.track, to);
    };
    const all = () => { for (const element of video.querySelectorAll("track")) sync(element); };
    const loaded = (event) => { if (event.target instanceof HTMLTrackElement) sync(event.target); };
    all();
    // A disabled track has no cues to move, so one turned on catches up.
    const tracks = video.textTracks;
    tracks.addEventListener("change", all);
    video.addEventListener("load", loaded, true);
    return () => {
      tracks.removeEventListener("change", all);
      video.removeEventListener("load", loaded, true);
    };
  });

  // Sized to the screen rather than the picture, so a wide film's subtitles read as large as any other's.
  let cueSize = $derived(Math.min(60, Math.max(14, Math.min(boxHeight, (boxWidth * 9) / 16) * 0.045)));
  let pictureHeight = $derived(frame ? Math.min(boxHeight, (boxWidth * frame.height) / frame.width) : boxHeight);
  // `.cues` sets this line height.
  let cueLine = $derived(cueSize * 1.35);
  let cueBottom = $derived(subtitleBottom(subtitleAt, { screen: boxHeight, picture: pictureHeight, text: cueHeight, line: cueLine, pair: cueLine * 2, floor: Math.max(8, boxHeight * 0.025) }));
  // Showing, the controls push subtitles up clear of them, and let them back down as they fade.
  let controlsTop = $derived(footer && footerHeight ? footerHeight - parseFloat(getComputedStyle(footer).paddingTop) + 8 : 0);
  let cueLift = $derived(chromeVisible && !mini ? Math.max(0, controlsTop - cueBottom) : 0);

  // ---- quality -------------------------------------------------------------
  /** Reopen the session where it is, at another quality or on another audio stream. */
  async function changeStream(change, message) {
    if (switching) return;
    switching = true;
    const at = positionMs();
    waiting = true;
    clearInterval(heartbeat);
    if ((await restartSession(burned, at, change)) && message) toast(message);
    switching = false;
  }
  function setQuality(next) {
    rememberQuality(next);
    if (!sameChoice(next, choice)) changeStream({ quality: next });
  }

  // ---- dialogue boost -------------------------------------------------------
  let boost = $derived(!!app.playbackPrefs.dialogueBoost);
  /** Shapes the sound here, made the first time boost is on: a media element can be connected only once. */
  let shaper = $state.raw(null);
  /** Changing it swaps in a fresh `<video>`, whose sound Web Audio doesn't have. */
  let element = $state(0);
  let foreign = $derived(!!playback.url && new URL(playback.url, location.href).origin !== location.origin);
  let shapeHere = $derived(boost && !playback.dialogueBoost && !foreign);
  let audioChannels = $derived(playback.decision?.target?.audioChannels ?? playback.decision?.source?.audioChannels ?? 2);
  $effect(() => {
    if (!video || !shapeHere || shaper) return;
    const stop = new AbortController();
    DialogueBoost.attach(video, stop.signal).then((made) => { if (made) shaper = made; });
    return () => stop.abort();
  });
  $effect(() => { shaper?.set(shapeHere, audioChannels); });
  function releaseSound() {
    shaper.close();
    shaper = null;
    element += 1;
  }
  // Where the sound can't be shaped here the server filters the stream, and
  // switching that takes a new session; so does AirPlay, which sends the
  // stream itself to the target, unshaped. A restart under way carries the
  // old choice, so this waits for it to land and compares again; and it asks
  // each session once, so a refused restart isn't asked for over and over.
  let boostAskedOf = null;
  $effect(() => {
    const wanted = boostOnServer(airplay.active);
    if (wanted === !!playback.dialogueBoost) { boostAskedOf = null; return; }
    if (switching || restarting != null || boostAskedOf === playback) return;
    boostAskedOf = playback;
    untrack(() => changeStream({ dialogueBoost: wanted }));
  });
  // Auto moves between the original and the ladder; along the ladder, hls.js adapts.
  $effect(() => {
    if (choice.kind !== "auto" || playback.room) return;
    return poll(() => {
      if (switching || restarting != null || !video || video.paused) return;
      // Once the original has been left, a session that still isn't a ladder had none to give.
      if (!playback.adaptive && !playback.leftOriginal && auto.struggling()) {
        auto.leftOriginal();
        changeStream({ leftOriginal: true }, "Lowered the quality to keep up with your connection");
      } else if (playback.adaptive && playback.leftOriginal && auto.recovered(hls?.bandwidthEstimate, playback.decision?.source?.bitrateBps)) {
        changeStream({ leftOriginal: false }, "Back to the original quality");
      }
    }, 1000);
  });
  let qualityName = $derived(choice.kind === "auto" ? "Auto" : choice.kind === "original" ? "Original" : playback.qualities?.find((q) => q.bitrateBps === choice.bitrateBps)?.label ?? megabits(choice.bitrateBps));
  const sourceText = (s) => [frameLabel(s?.width, s?.height), megabits(s?.bitrateBps)].filter(Boolean).join(" · ");

  const trackLabel = (track) => subtitleLabel(track, track.index);

  /** Report a problem with what's playing, with where it is and how it's playing. */
  function reportHere() {
    const showing = burned ?? subtitleIndex;
    const subtitle = showing == null ? null : subtitleTracks.find((track) => track.index === showing) ?? delivered.find((track) => track.index === showing);
    openReport({
      work: playback.work,
      editionId: playback.edition?.id ?? null,
      mediaFileId: playback.mediaFileId ?? null,
      playback: {
        positionMs: positionMs(),
        audio: audioOptions.find((option) => option.value === audioPlaying)?.label ?? null,
        subtitles: subtitle ? trackLabel(subtitle) : null,
        plan: playback.decision?.plan ?? null,
        reasons: playback.decision?.reasons?.map((reason) => reason.code) ?? [],
      },
      player: true,
    });
  }

  // ---- playback info ------------------------------------------------------
  function videoText(s) {
    if (!s?.videoCodec) return "none";
    return [codecName(s.videoCodec), profileName(s.videoProfile), levelName(s.videoCodec, s.videoLevel), s.width && `${s.width}×${s.height}`, s.bitDepth && `${s.bitDepth}-bit`, s.videoRange && s.videoRange !== "SDR" && s.videoRange.replace(/_/g, " ")].filter(Boolean).join(" · ");
  }
  const audioText = (s) => s?.audioCodec ? [s.audioCodec.toUpperCase(), s.audioChannels && `${s.audioChannels} ch`].filter(Boolean).join(" · ") : "none";
  const rate = (bps) => bps ? `${(bps / 1e6).toFixed(1)} Mb/s` : null;
  const flow = (from, to) => from === to ? from : `${from} → ${to}`;

  $effect(() => {
    if (!infoOpen) return;
    const tick = () => {
      if (!video) return;
      const quality = video.getVideoPlaybackQuality?.();
      const ranges = video.buffered;
      let ahead = 0;
      for (let i = 0; i < ranges.length; i++) if (ranges.start(i) <= video.currentTime && video.currentTime <= ranges.end(i)) ahead = ranges.end(i) - video.currentTime;
      stats = {
        size: video.videoWidth ? `${video.videoWidth}×${video.videoHeight}` : "—",
        dropped: quality ? `${quality.droppedVideoFrames} / ${quality.totalVideoFrames}` : "—",
        buffer: `${ahead.toFixed(1)} s`,
        bandwidth: rate(hls?.bandwidthEstimate),
        level: rate(hls?.levels?.[hls.currentLevel]?.bitrate),
      };
    };
    tick();
    return poll(tick, 1000);
  });

  function key(event) {
    // The subtitle search sits inside the player so it shows in fullscreen;
    // its keys are its own.
    if (event.target instanceof HTMLInputElement || searchingSubtitles || mini) return;
    // So are those of a dialog mounted in it, a problem report's among them.
    const dialog = event.target.closest?.("[role=dialog]");
    if (dialog && dialog !== root) return;
    // Its menus mount inside it too, and their arrows and Escape are theirs, as
    // the arrows are the tabs' under the picture.
    if (event.target.closest?.("[role=menu], [role=tablist]")) return;
    const handled = {
      " ": toggle, k: toggle,
      ArrowLeft: () => skip(-skipStep), j: () => skip(-skipStep),
      ArrowRight: () => skip(skipStep), l: () => skip(skipStep),
      ArrowUp: () => { volume = Math.min(1, volume + 0.05); muted = false; pulse(SpeakerHigh); },
      ArrowDown: () => { volume = Math.max(0, volume - 0.05); pulse(volume ? SpeakerLow : SpeakerSlash); },
      m: () => { muted = !muted; pulse(muted ? SpeakerSlash : SpeakerHigh); },
      f: toggleFullscreen,
      p: togglePip,
      n: () => next && playNext(),
      s: () => !isGuest && skipSegment(),
      i: () => (infoOpen = !infoOpen),
      c: () => { if (stops.length) stripOpen = !stripOpen; },
      g: () => nudgeShift(-1),
      h: () => nudgeShift(1),
      Escape: () => { if (!document.fullscreenElement) leave(); },
      Home: () => seekTo(0),
    }[event.key];
    if (!handled) return;
    event.preventDefault();
    event.stopPropagation();
    handled();
    showChrome();
  }

  // ---- scrubber + trickplay ---------------------------------------------
  let bar = $state();
  function timeAt(event) {
    const rect = bar.getBoundingClientRect();
    return Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * duration;
  }
  function scrubMove(event) {
    if (!duration) return;
    const time = timeAt(event);
    hover = { time, x: ((time / duration) * 100) };
    if (scrubbing) current = time;
  }
  function scrubDown(event) {
    if (!duration || isGuest) return;
    scrubbing = true;
    bar.setPointerCapture(event.pointerId);
    current = timeAt(event);
  }
  function scrubUp(event) {
    if (!scrubbing) return;
    scrubbing = false;
    seekTo(timeAt(event));
    showChrome();
  }
  function scrubKey(event) {
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") { event.preventDefault(); event.stopPropagation(); skip(event.key === "ArrowLeft" ? -skipStep : skipStep); }
  }

  function sprite(time) {
    if (!trick?.sheets?.length) return null;
    const perSheet = trick.tileColumns * trick.tileRows;
    const index = Math.floor((time * 1000) / trick.intervalMs);
    const sheet = trick.sheets.find((item) => item.index === Math.floor(index / perSheet));
    if (!sheet) return null;
    const within = index % perSheet;
    return { url: mediaUrl(sheet.url), x: (within % trick.tileColumns) * trick.thumbWidth, y: Math.floor(within / trick.tileColumns) * trick.thumbHeight, w: trick.thumbWidth, h: trick.thumbHeight };
  }
  let preview = $derived(hover ? sprite(hover.time) : null);
  let hoverChapter = $derived(hover ? [...chapters].reverse().find((chapter) => chapter.positionMs <= hover.time * 1000) : null);

  // ---- chapters -----------------------------------------------------------
  const STOP_WIDTH = 208;
  let stops = $derived(chapterStops(chapters, !!trick?.sheets?.length, edition?.runtimeMs));
  let stripOpen = $state(false);
  let strip = $state();
  let currentStop = $derived(stops.reduce((found, stop, index) => (stop.positionMs <= current * 1000 ? index : found), 0));
  // Open on where the viewer is, ready for the arrows.
  $effect(() => {
    if (!stripOpen || !strip) return;
    untrack(() => {
      const here = strip.children[currentStop]?.querySelector("button");
      here?.focus({ preventScroll: true });
      here?.scrollIntoView({ inline: "center", block: "nearest" });
    });
  });
  function closeStrip() {
    stripOpen = false;
    root?.focus({ preventScroll: true });
  }
  function chooseStop(stop) {
    seekTo(stop.positionMs / 1000);
    closeStrip();
  }
  function stripKey(event) {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeStrip(); return; }
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    event.stopPropagation();
    const item = event.target.closest("li");
    (event.key === "ArrowLeft" ? item?.previousElementSibling : item?.nextElementSibling)?.querySelector("button")?.focus();
    showChrome();
  }

  // ---- watch-room sync ----------------------------------------------------
  // The host's player drives the room; guests follow its events.
  function roomSend(action) {
    if (!playback.room?.isHost || suppressRoomEcho) return;
    request(new ControlWatchRoomStore(), { id: playback.room.id, action, position: positionMs() }).catch(() => {});
  }

  // Server clock minus ours, from event timestamps, so drift doesn't hinge
  // on the two clocks agreeing.
  let clockSkew = 0;
  async function follow(room) {
    if (!room || !video) return;
    if (room.state === "ENDED" || room.state === "STOPPED") { toast("The host ended the watch room"); close(); return; }
    const elapsed = room.state === "PLAYING" ? (Date.now() + clockSkew - Date.parse(room.updatedAt)) / 1000 : 0;
    const target = room.positionMs / 1000 + Math.max(0, elapsed);
    suppressRoomEcho = true;
    if (Math.abs(mediaTime() - target) > 2) seekMedia(target);
    if (room.state === "PLAYING" && video.paused) await video.play().catch(() => {});
    if (room.state !== "PLAYING" && !video.paused) video.pause();
    suppressRoomEcho = false;
  }

  const roomEvents = new WatchRoomEventsStore();
  $effect(() => {
    if (!playback.room || playback.room.isHost) return;
    const id = playback.room.id;
    let sequence = -1;
    const apply = (room) => {
      if (!room || room.sequence < sequence) return;
      sequence = room.sequence;
      follow(room);
    };
    // Events missed while the socket was down are gone: resync on
    // reconnect, and now and then in case one slipped through.
    const resync = () => request(new WatchRoomStore(), { id }).then((data) => apply(data.watchRoom), () => {});
    const unsubscribe = roomEvents.subscribe((result) => {
      const event = result.data?.watchRoomEvents;
      if (!event) return;
      clockSkew = Date.parse(event.serverTimestamp) - Date.now();
      apply(event.room);
    });
    roomEvents.listen({ room: id });
    resync();
    const stopPolling = poll(resync, 15_000);
    const stopReconnect = onReconnect(resync);
    return () => {
      unsubscribe();
      roomEvents.unlisten();
      stopPolling();
      stopReconnect();
    };
  });

  // What another of the viewer's devices may do to this player; each answers on screen as a key would.
  $effect(() => {
    const mine = {
      play: () => { video?.play().catch(() => {}); showChrome(); },
      pause: () => { video?.pause(); showChrome(); },
      seekTo: (seconds) => { seekTo(seconds); showChrome(); reportSoon(); },
      stop: () => { void close(); },
      finish,
      state: () => {
        if (!playback.workId) return null;
        return { workId: playback.workId, state: waiting ? "BUFFERING" : paused ? "PAUSED" : "PLAYING", positionMs: positionMs(), durationMs: duration > 0 ? Math.round(duration * 1000) : null };
      },
    };
    transport.current = mine;
    reportSoon();
    return () => { if (transport.current === mine) { transport.current = null; reportSoon(); } };
  });

  $effect(() => {
    if (!video || !canAirPlay) return;
    const available = (event) => { airplay.available = event.availability === "available"; };
    const wireless = () => { airplay.active = !!video.webkitCurrentPlaybackTargetIsWireless; };
    video.addEventListener("webkitplaybacktargetavailabilitychanged", available);
    video.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", wireless);
    return () => {
      video.removeEventListener("webkitplaybacktargetavailabilitychanged", available);
      video.removeEventListener("webkitcurrentplaybacktargetiswirelesschanged", wireless);
    };
  });

  $effect(() => {
    const onFullscreen = () => {
      fullscreen = !!document.fullscreenElement;
      // Leaving fullscreen lets go of any rotation held for it.
      if (!fullscreen) unlockRotation();
    };
    document.addEventListener("fullscreenchange", onFullscreen);
    showChrome();
    root?.focus();
    return () => {
      document.removeEventListener("fullscreenchange", onFullscreen);
      clearTimeout(idleTimer); clearInterval(heartbeat); clearInterval(countdownTimer); clearTimeout(restartTimer); clearTimeout(holdTimer);
      seekBubble.reset();
      saveShift(false);
      shaper?.close();
      finish();
    };
  });
</script>

<svelte:window onpagehide={pageExit} />

{#snippet infoPanel()}
  {@const decision = playback.decision}
  <aside class="info" aria-label="Playback info">
    <div class="info-head"><strong>Playback info</strong><button class="ctl small" aria-label="Close playback info" onclick={() => (infoOpen = false)}><X size={16} /></button></div>
    <dl>
      <dt>Mode</dt><dd>{decision ? PLAN_LABELS[decision.plan] ?? decision.plan  : "—"}</dd>
      {#if decision?.reasons?.length}<dt>Why</dt><dd><ul>{#each decision.reasons as reason (reason.code)}<li>{reason.description}</li>{/each}</ul></dd>{/if}
      {#if decision}
        <dt>Container</dt><dd>{flow(decision.source.container ?? "?", decision.target.container ?? "?")}</dd>
        <dt>Video</dt><dd>{flow(videoText(decision.source), videoText(decision.target))}</dd>
        <dt>Audio</dt><dd>{flow(audioText(decision.source), audioText(decision.target))}</dd>
        {#if decision.encoder}<dt>Encoder</dt><dd>{decision.encoder}{decision.hardware ? " (hardware)" : ""}{decision.audioEncoder ? ` · audio ${decision.audioEncoder}` : ""}{decision.tonemap ? " · HDR → SDR tonemap" : ""}</dd>{/if}
        {#if rate(decision.target.bitrateBps)}<dt>Bitrate</dt><dd>{rate(decision.target.bitrateBps)}</dd>{/if}
      {/if}
      <dt>Quality</dt><dd>{choice.kind === "auto" ? "Auto" : choice.kind === "original" ? "Original" : "Pinned"}{stepName ? ` · ${stepName}${level?.bitrate ? ` at ${megabits(level.bitrate)}` : ""}` : ""}</dd>
      {#if stats}
        <dt>Decoded</dt><dd class="tabular">{stats.size}</dd>
        <dt>Dropped</dt><dd class="tabular">{stats.dropped}</dd>
        <dt>Buffer</dt><dd class="tabular">{stats.buffer}</dd>
        {#if stats.bandwidth}<dt>Bandwidth</dt><dd class="tabular">{stats.bandwidth}{stats.level ? ` (stream ${stats.level})` : ""}</dd>{/if}
      {/if}
    </dl>
  </aside>
{/snippet}

{#snippet upNextCard()}
  <div class="up-next" role="status">
    <div class="thumb"><Artwork work={next} kind="thumb" width={220} /><svg viewBox="0 0 36 36" aria-hidden="true"><circle cx="18" cy="18" r="16" style:stroke-dashoffset={100 - countdown * 10} /></svg></div>
    <div class="text"><small>Up next in {countdown}s</small><strong>{next.title}</strong></div>
    <div class="row"><button class="btn light sm" onclick={playNext}><Play size={14} weight="fill" />Play now</button><button class="btn glass sm" onclick={cancelCountdown}>Cancel</button></div>
  </div>
{/snippet}

<!-- Subtitles and Settings sit in the bottom bar, or at the top of a phone's upright picture. -->
{#snippet subtitleMenu(side)}
  {#if !isGuest}
    <Menu portal={root} {side} width={260} bind:open={subtitlesOpen} onkeydown={subtitlesKeys}>
      {#snippet trigger(props)}<button {...props} class="ctl" class:on={subtitleIndex != null} aria-label="Subtitles"><Subtitles size={20} /></button>{/snippet}
      <div class="paged" class:moved={subtitlesMoved} class:back={subtitlesPage === "main"} bind:this={subtitlesBody}>
      {#if subtitlesPage === "timing"}
        <DropdownMenu.Item class="nf-menu-item settings-back" closeOnSelect={false} onSelect={() => showSubtitles("main")}><CaretLeft size={17} /><span>Timing</span></DropdownMenu.Item>
        <div class="nf-menu-sep"></div>
        <div class="timing">
          <DropdownMenu.Item class="nf-menu-item" data-current closeOnSelect={false} onpointerdown={(event) => holdShift(event, -1)} onpointerup={releaseShift} onpointercancel={releaseShift} onSelect={() => selectShift(-1)}><Minus size={17} /><span>Earlier</span></DropdownMenu.Item>
          <output class="tabular" aria-live="polite">{subtitleTiming(subtitleShift)}</output>
          <DropdownMenu.Item class="nf-menu-item" closeOnSelect={false} onpointerdown={(event) => holdShift(event, 1)} onpointerup={releaseShift} onpointercancel={releaseShift} onSelect={() => selectShift(1)}><span>Later</span><Plus size={17} /></DropdownMenu.Item>
        </div>
        <DropdownMenu.Item class="nf-menu-item" closeOnSelect={false} disabled={!subtitleShift} onSelect={() => setShift(0)}><ArrowCounterClockwise size={17} /><span>Reset</span></DropdownMenu.Item>
      {:else}
      <div class="nf-menu-label">Subtitles</div>
      <MenuItem icon={subtitleIndex == null ? Check : null} onSelect={() => chooseSubtitle(null)}>Off</MenuItem>
      {#each delivered as track (track.index)}<MenuItem icon={subtitleIndex === track.index && burned == null ? Check : null} onSelect={() => chooseSubtitle(track.index)}>{trackLabel(track)}</MenuItem>{/each}
      {#each burnable as track (track.index)}<MenuItem icon={burned === track.index ? Check : null} hint={delivered.some((item) => item.index === track.index) ? "styled" : "burn in"} onSelect={() => chooseSubtitle(track.index, true)}>{trackLabel(track)}</MenuItem>{/each}
      {#if delivered.length}
        <div class="nf-menu-sep"></div>
        <div class="nf-menu-label">Position</div>
        {#each Object.entries(SUBTITLE_PLACES) as [value, label] (value)}<MenuItem icon={subtitleAt === value ? Check : null} onSelect={() => (subtitleAt = value)}>{label}</MenuItem>{/each}
      {/if}
      <div class="nf-menu-sep"></div>
      <MenuItem icon={MagnifyingGlass} onSelect={() => (searchingSubtitles = true)}>Search online…</MenuItem>
      {#if showingSubtitle != null}
        <DropdownMenu.Item class="nf-menu-item" data-opens="timing" closeOnSelect={false} onSelect={() => showSubtitles("timing")}>
          <Timer size={17} /><span>Timing</span><small>{subtitleTiming(subtitleShift)}</small><CaretRight size={15} class="caret" />
        </DropdownMenu.Item>
      {/if}
      {/if}
      </div>
    </Menu>
  {/if}
{/snippet}

{#snippet settingsMenu(side)}
  <Menu portal={root} {side} width={260} bind:open={settingsOpen} onkeydown={settingsKeys}>
    {#snippet trigger(props)}<button {...props} class="ctl" aria-label="Settings"><Gear size={20} /></button>
{/snippet}
  <div class="paged" class:moved={settingsMoved} class:back={settingsPage === "main"} bind:this={settingsBody}>
    {#if settingsPage === "quality"}
      <DropdownMenu.Item class="nf-menu-item settings-back" closeOnSelect={false} onSelect={() => showSettings("main")}><CaretLeft size={17} /><span>Quality</span></DropdownMenu.Item>
      <div class="nf-menu-sep"></div>
      <DropdownMenu.Item class="nf-menu-item" data-current={choice.kind === "original" || undefined} onSelect={() => setQuality({ kind: "original" })}><span class="quality">Original<small>{sourceText(playback.decision?.source)}</small></span><Check size={17} class="tick {choice.kind === 'original' ? 'on' : ''}" /></DropdownMenu.Item>
      <DropdownMenu.Item class="nf-menu-item" data-current={choice.kind === "auto" || undefined} onSelect={() => setQuality({ kind: "auto" })}><span class="quality">Auto<small>adapts to your connection</small></span><Check size={17} class="tick {choice.kind === 'auto' ? 'on' : ''}" /></DropdownMenu.Item>
      {#each playback.qualities ?? [] as quality (quality.bitrateBps)}
        {@const on = choice.kind === "pinned" && choice.bitrateBps === quality.bitrateBps}
        <DropdownMenu.Item class="nf-menu-item" data-current={on || undefined} onSelect={() => setQuality({ kind: "pinned", bitrateBps: quality.bitrateBps })}><span class="quality">{quality.label}<small>{megabits(quality.bitrateBps)}</small></span><Check size={17} class="tick {on ? 'on' : ''}" /></DropdownMenu.Item>
      {/each}
    {:else}
      {#if !isGuest && playback.qualities?.length}
        <DropdownMenu.Item class="nf-menu-item" data-opens="quality" closeOnSelect={false} onSelect={() => showSettings("quality")}>
          <SlidersHorizontal size={17} /><span>Quality</span><small>{qualityName}</small><CaretRight size={15} class="caret" />
        </DropdownMenu.Item>
        <div class="nf-menu-sep"></div>
      {/if}
      <MenuItem icon={infoOpen ? Check : Info} hint="i" onSelect={() => (infoOpen = !infoOpen)}>Playback info</MenuItem>
      <MenuItem icon={backdrop ? Check : ImageSquare} onSelect={() => (backdrop = !backdrop)}>Blurred background</MenuItem>
      <MenuItem icon={miniPlayer.enabled ? Check : ArrowsInSimple} onSelect={() => setMiniPlayer(!miniPlayer.enabled)}>Keep playing when I go back</MenuItem>
      {#if canLockRotation && !rotationRefused}<MenuItem icon={rotationLocked ? Check : DeviceRotate} onSelect={toggleRotationLock}>Lock rotation</MenuItem>{/if}
      {#if canReport(playback.work, !!servers.active)}<div class="nf-menu-sep"></div><MenuItem icon={Flag} onSelect={reportHere}>Report a problem</MenuItem>{/if}
      {#if !isGuest}
        <div class="nf-menu-sep"></div>
        <div class="nf-menu-label">Skip by</div>
        <!-- One row, for the same reason Quality opens in place. -->
        <DropdownMenu.RadioGroup class="skip-steps" value={String(skipStep)} onValueChange={(value) => (skipStep = Number(value))}>
          {#each SKIP_STEPS as step (step)}<DropdownMenu.RadioItem class="nf-menu-item" value={String(step)} closeOnSelect={false} aria-label="{step} seconds">{step} s</DropdownMenu.RadioItem>{/each}
        </DropdownMenu.RadioGroup>
      {/if}
    {/if}
  </div>
</Menu>
{/snippet}

{#if theater && !mini}<div class="theater {theater}" bind:this={curtain} aria-hidden="true" onanimationend={() => { if (theater === "down") theater = null; }}></div>{/if}
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="player"
  class:idle={!chromeVisible && !mini}
  class:mini
  class:entering={theater === "down"}
  class:leaving={theater === "up"}
  inert={theater === "up"}
  class:upright={pageMode}
  bind:this={root}
  data-corner={mini ? place.corner : undefined}
  style:--mini-w="{place.width}px"
  style:--mini-x="{place.x}px"
  style:--mini-y="{place.y}px"
  style:translate={shift ? `${shift.x}px ${shift.y}px` : undefined}
  role={mini ? "region" : "dialog"}
  aria-modal={mini ? undefined : "true"}
  aria-label={mini ? `Mini player: ${playback.title}` : `Playing ${playback.title}`}
  tabindex={mini ? -1 : 0}
  onkeydown={key}
  onpointermove={rootPointerMove}
  onpointerup={rootPointerUp}
>
  <div class="stage" bind:this={stage} bind:clientWidth={boxWidth} bind:clientHeight={boxHeight}>
    {#if playback.work && backdrop}<div class="poster-bg" aria-hidden="true"><Artwork work={playback.work} kind="backdrop" width={1280} rounded={false} /></div>{/if}

    {#key element}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video
        bind:this={video}
        playsinline
        preload="auto"
        onpointerdown={(event) => (pointerKind = event.pointerType)}
        onclick={surfaceClick}
        ondblclick={() => { if (pointerKind !== "touch") toggleFullscreen(); }}
        onloadedmetadata={onLoaded}
        onresize={() => (frame = video.videoWidth ? { width: video.videoWidth, height: video.videoHeight } : null)}
        onenterpictureinpicture={() => (pip = true)}
        onleavepictureinpicture={() => (pip = false)}
        ondurationchange={() => (duration = timeline() || duration)}
        ontimeupdate={onTime}
        onratechange={() => (speed = video.playbackRate)}
        onplaying={onPlaying}
        onpause={onPause}
        onwaiting={() => { waiting = true; reportSoon(); if (!video.seeking) auto.stalled(); }}
        onseeking={() => auto.settle()}
        oncanplay={() => (waiting = false)}
        onseeked={() => { if (restarting == null) roomSend(video.paused ? "PAUSE" : "SEEK"); }}
        onended={onEnded}
        onerror={() => { if (video?.error) error = "Your browser couldn’t decode this stream."; }}
      >{#each delivered as track (track.url)}<track kind="subtitles" src={track.url} srclang={track.language ?? ""} label={trackLabel(track)} data-index={track.index} />{/each}</video>
    {/key}

    {#if cues.length}
      <div class="cues" bind:clientHeight={cueHeight} style:bottom="{cueBottom}px" style:translate="0 {-cueLift}px" style:font-size="{cueSize}px">
        {#each cues as cue (cue)}<p><span {@attach (node) => node.replaceChildren(cue.getCueAsHTML())}></span></p>{/each}
      </div>
    {/if}

    {#if waiting && !error}<div class="center waiting"><span class="loader"></span></div>{/if}
    {#if flash}{#key flash.key}<div class="center flash" class:back={flash.side < 0} class:ahead={flash.side > 0} class:labelled={flash.label} aria-hidden="true"><span><flash.icon size={flash.label ? 24 : 34} weight={flash.icon === Play || flash.icon === Pause ? "fill" : undefined} />{#if flash.label}<strong class="tabular">{flash.label}</strong>{/if}</span></div>{/key}{/if}

    {#if error && mini}
      <div class="center mini-error" role="alert"><WarningCircle size={22} /><span class="sr-only">{error}</span></div>
    {:else if error}
      <div class="center error" role="alert">
        <WarningCircle size={30} />
        <p>{error}</p>
        <div class="row"><button class="btn light" onclick={() => restartSession(burned, positionMs())}>Try again</button><button class="btn glass" onclick={close}>Close</button></div>
      </div>
    {/if}

    {#if pageMode}<span class="line-progress" aria-hidden="true" style:width="{duration ? (current / duration) * 100 : 0}%"></span>{/if}
    {#if mini}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="mini-ui" class:revealed={miniHovered || miniRevealed}
        onpointerenter={(event) => { if (event.pointerType !== "touch") miniHovered = true; }}
        onpointerleave={(event) => { if (event.pointerType !== "touch") miniHovered = false; }}
        onpointerdown={miniDown} onpointermove={miniMove} onpointerup={miniUp} onpointercancel={miniCancel} onclickcapture={miniClick}>
        <span class="mini-progress" style:width="{duration ? (current / duration) * 100 : 0}%"></span>
        <span class="grip" aria-hidden="true"></span>
        <button class="mini-btn expand" aria-label="Expand player" onclick={() => resize(false)}><CornersOut size={22} /></button>
        <div class="mini-text"><strong>{playback.title}</strong>{#if playback.subtitle}<small>{playback.subtitle}</small>{/if}</div>
        {#if !isGuest}<button class="mini-btn play" aria-label={paused ? "Play" : "Pause"} onclick={toggle}>{#if paused}<Play size={18} weight="fill" />{:else}<Pause size={18} weight="fill" />{/if}</button>{/if}
        <button class="mini-btn close" aria-label="Close player" onclick={close}><X size={18} /></button>
      </div>
    {:else}
    <header class="top chrome">
      <button class="icon-btn glass" aria-label={canMinimize() ? "Back to browsing" : "Close player"} onclick={leave}><ArrowLeft size={20} /></button>
      <div class="title">
        <strong>{playback.title}</strong>
        {#if playback.subtitle || playback.room}<small>{#if playback.room}<span class="dot live"></span>Watch room · {playback.room.isHost ? "you’re hosting" : "synced to host"}{#if playback.subtitle}{" · "}{/if}{/if}{playback.subtitle ?? ""}</small>{/if}
      </div>
      <Chip label={routeLabel} fullLabel="Playback info: {routeLabel}" look="outline" selected={infoOpen} onclick={() => (infoOpen = !infoOpen)} />
      {#if pageMode}{@render subtitleMenu("bottom")}{@render settingsMenu("bottom")}{/if}
      {#if canMinimize()}<button class="icon-btn glass" aria-label="Close player" onclick={close}><X size={20} /></button>{/if}
    </header>

    {#if infoOpen && !pageMode}{@render infoPanel()}{/if}

    {#if !isGuest}
      <!-- Touch screens play, pause and skip from the middle, where thumbs are. -->
      <div class="middle chrome">
        <button class="ctl" aria-label="Back {skipStep} seconds" onclick={() => skip(-skipStep, false)}><SkipIcon seconds={skipStep} back size={30} /></button>
        <button class="ctl play" aria-label={paused ? "Play" : "Pause"} onclick={() => toggle(false)}>{#if waiting && !error}<span class="loader"></span>{:else if paused}<Play size={34} weight="fill" />{:else}<Pause size={34} weight="fill" />{/if}</button>
        <button class="ctl" aria-label="Forward {skipStep} seconds" onclick={() => skip(skipStep, false)}><SkipIcon seconds={skipStep} size={30} /></button>
      </div>
    {/if}

    {#if offer?.kind === "skip" && skipNow === "ask"}
      {#key offer.segment.startMs}
        <button class="skip-offer" onclick={skipSegment}><SkipForward size={16} />{offer.label}</button>
        {#if markerCredit}<span class="marker-credit">Markers from {#if webUrl(markerCredit.url)}<a href={webUrl(markerCredit.url)} target="_blank" rel="noopener noreferrer">{markerCredit.name}</a>{:else}{markerCredit.name}{/if}</span>{/if}
      {/key}
    {/if}

    {#if countdown != null && next && !pageMode}{@render upNextCard()}{/if}

    <footer class="bottom chrome" bind:this={footer} bind:clientHeight={footerHeight}>
      {#if stripOpen && stops.length}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
        <ol class="strip" bind:this={strip} aria-label={chapters.length ? "Chapters" : "Scenes"} onkeydown={stripKey}>
          {#each stops as stop, index (`${stop.positionMs}:${index}`)}
            {@const thumb = sprite(stop.positionMs / 1000)}
            <li>
              <button class:here={index === currentStop} onclick={() => chooseStop(stop)}>
                <span class="stop-frame" style:--k={thumb ? STOP_WIDTH / thumb.w : 1} style:aspect-ratio={thumb ? `${thumb.w} / ${thumb.h}` : "16 / 9"}>
                  {#if thumb}<span class="sprite" style:width="{thumb.w}px" style:height="{thumb.h}px" style:background-image="url({thumb.url})" style:background-position="-{thumb.x}px -{thumb.y}px"></span>{/if}
                </span>
                <strong>{stop.title || `${chapters.length ? "Chapter" : "Scene"} ${index + 1}`}</strong>
                <small class="tabular">{timecode(stop.positionMs)}</small>
              </button>
            </li>
          {/each}
        </ol>
      {/if}
      <div class="scrub" bind:this={bar} role="slider" tabindex="0" aria-label="Seek" aria-valuemin="0" aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(current)} aria-valuetext={timecode(current * 1000)}
        onpointermove={scrubMove} onpointerleave={() => { if (!scrubbing) hover = null; }} onpointerdown={scrubDown} onpointerup={scrubUp} onkeydown={scrubKey} class:active={scrubbing || hover}>
        <div class="rail">
          <span class="buffer" style:width="{duration ? (buffered / duration) * 100 : 0}%"></span>
          <span class="played" style:width="{duration ? (current / duration) * 100 : 0}%"></span>
          {#each chapters as chapter}{#if duration && chapter.positionMs > 0}<span class="tick" style:left="{(chapter.positionMs / 1000 / duration) * 100}%"></span>{/if}{/each}
          {#if duration}{#each segments as segment, index (`${segment.kind}:${segment.startMs}:${index}`)}<span class="segment-zone" style:left="{(segment.startMs / 1000 / duration) * 100}%" style:width="{((segment.endMs - segment.startMs) / 1000 / duration) * 100}%"></span>{/each}{/if}
          <span class="knob" class:bubble={bubble.phase === "holding"} class:settling={bubble.phase === "settling"} style:--at={duration ? (current / duration) * 100 : 0} style:--label="{labelWidth}px" aria-hidden="true"><span class="label tabular" bind:offsetWidth={labelWidth}>{bubble.label}</span></span>
        </div>
        {#if hover}
          <div class="preview" style:left="clamp(90px, {hover.x}%, calc(100% - 90px))">
            {#if preview}<span class="sprite" style:width="{preview.w}px" style:height="{preview.h}px" style:background-image="url({preview.url})" style:background-position="-{preview.x}px -{preview.y}px"></span>{/if}
            {#if hoverChapter?.title}<small>{hoverChapter.title}</small>{/if}
            <strong class="tabular">{timecode(hover.time * 1000)}</strong>
          </div>
        {/if}
      </div>

      <div class="controls">
        {#if !isGuest}
          <Tip portal={root} text={paused ? "Play" : "Pause"} hint="k">{#snippet children(props)}<button {...props} class="ctl big pointer" aria-label={paused ? "Play" : "Pause"} onclick={toggle}>{#if paused}<Play size={24} weight="fill" />{:else}<Pause size={24} weight="fill" />{/if}</button>{/snippet}</Tip>
          <Tip portal={root} text="Back {skipStep}s" hint="j">{#snippet children(props)}<button {...props} class="ctl pointer" aria-label="Back {skipStep} seconds" onclick={() => skip(-skipStep)}><SkipIcon seconds={skipStep} back /></button>{/snippet}</Tip>
          <Tip portal={root} text="Forward {skipStep}s" hint="l">{#snippet children(props)}<button {...props} class="ctl pointer" aria-label="Forward {skipStep} seconds" onclick={() => skip(skipStep)}><SkipIcon seconds={skipStep} /></button>{/snippet}</Tip>
          {#if next}<Tip portal={root} text="Next: {next.title}" hint="n">{#snippet children(props)}<button {...props} class="ctl" aria-label="Next" onclick={playNext}><SkipForward size={20} /></button>{/snippet}</Tip>{/if}
        {/if}
        <div class="volume">
          <button class="ctl" aria-label={muted ? "Unmute" : "Mute"} onclick={() => (muted = !muted)}>{#if muted || volume === 0}<SpeakerSlash size={21} />{:else if volume < 0.5}<SpeakerLow size={21} />{:else}<SpeakerHigh size={21} />{/if}</button>
          <Slider.Root type="single" bind:value={() => (muted ? 0 : volume), (next) => { volume = next; muted = next === 0; }} min={0} max={1} step={0.01} class="vol-slider" aria-label="Volume">
            <span class="vol-track"><Slider.Range class="vol-range" /></span>
            <Slider.Thumb index={0} class="vol-thumb" />
          </Slider.Root>
        </div>
        <span class="time tabular">{timecode(current * 1000)} <span>/ {timecode(duration * 1000)}</span>{#if ends}<span class="ends">{ends}</span>{/if}</span>
        <span class="spacer"></span>
        {#if stops.length && !pageMode}
          <Tip portal={root} text={chapters.length ? "Chapters" : "Scenes"} hint="c">{#snippet children(props)}<button {...props} class="ctl" class:on={stripOpen} aria-label={chapters.length ? "Chapters" : "Scenes"} aria-expanded={stripOpen} onclick={() => (stripOpen = !stripOpen)}><Stack size={20} /></button>{/snippet}</Tip>
        {/if}
        <Menu portal={root} side="top" width={260}>
          {#snippet trigger(props)}<button {...props} class="ctl" class:on={boost} aria-label="Audio">{#if audioOptions.length > 1}<Translate size={20} />{:else}<UserSound size={20} />{/if}</button>{/snippet}
          {#if audioOptions.length > 1}
            <div class="nf-menu-label">Audio</div>
            {#each audioOptions as option (option.value)}<MenuItem icon={audioPlaying === option.value ? Check : null} hint={option.hint || undefined} onSelect={() => chooseAudio(option.value)}>{option.label}</MenuItem>{/each}
            <div class="nf-menu-sep"></div>
          {/if}
          <DropdownMenu.CheckboxItem class="nf-menu-item boost" checked={boost} closeOnSelect={false} onCheckedChange={setDialogueBoost}>
            <UserSound size={17} /><span>Dialogue boost<small class="detail">Lifts speech over music and effects</small></span><span class="switch-look" aria-hidden="true"></span>
          </DropdownMenu.CheckboxItem>
        </Menu>
        {#if !pageMode}{@render subtitleMenu("top")}{/if}
        {#if !pageMode}{@render settingsMenu("top")}{/if}
        {#if airplay.available}<Tip portal={root} text={airplay.active ? "Playing with AirPlay" : "AirPlay"}>{#snippet children(props)}<button {...props} class="ctl" class:on={airplay.active} aria-label="AirPlay" aria-pressed={airplay.active} onclick={() => video.webkitShowPlaybackTargetPicker()}><svg viewBox="0 0 24 24" width="20" height="20" fill="currentColor" aria-hidden="true"><path d={siAirplayvideo.path} /></svg></button>{/snippet}</Tip>{/if}
        {#if document.pictureInPictureEnabled}<Tip portal={root} text="Picture in picture" hint="p">{#snippet children(props)}<button {...props} class="ctl" aria-label="Picture in picture" onclick={togglePip}><PictureInPicture size={20} /></button>{/snippet}</Tip>{/if}
        {#if document.fullscreenEnabled}<Tip portal={root} text={fullscreen ? "Exit fullscreen" : "Fullscreen"} hint="f">{#snippet children(props)}<button {...props} class="ctl" aria-label="Fullscreen" onclick={pageMode ? goLandscape : toggleFullscreen}>{#if fullscreen}<CornersIn size={20} />{:else}<CornersOut size={20} />{/if}</button>{/snippet}</Tip>{/if}
      </div>
    </footer>
    {/if}
  </div>
  {#if pageMode}
    <div class="details" style:--stage-h="{boxHeight}px">
      {#if countdown != null && next}{@render upNextCard()}{/if}
      {#if infoOpen}{@render infoPanel()}{/if}
      <PlayerDetails work={playback.work} title={playback.title} subtitle={playback.subtitle} onplay={playEpisode} {stops} scenes={!chapters.length} playingStop={currentStop} thumbAt={sprite} onseek={(stop) => seekTo(stop.positionMs / 1000)} onopen={openFromDetails} />
    </div>
  {/if}
  {#if playback.mediaFileId}
    <ReportDialog portal={root} />
    <SubtitleSearch bind:open={searchingSubtitles} mediaFileId={playback.mediaFileId} portal={root} onpick={useDownloadedSubtitle} />
  {/if}
</div>

<style>
  .quality { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; width: 100%; }
  .paged.moved { animation: settings-in 200ms var(--ease-out); }
  .paged.moved.back { animation-name: settings-back; }
  @keyframes settings-in { from { opacity: 0; transform: translateX(16px); } }
  @keyframes settings-back { from { opacity: 0; transform: translateX(-16px); } }
  .paged :global([data-opens] small) { font-variant-numeric: tabular-nums; }
  .paged :global([data-opens] .caret) { margin-left: -5px; color: var(--text-3); }
  .paged :global(.settings-back) { color: var(--text); font-weight: 600; }
  .quality small { color: var(--text-3); font-size: 0.78rem; font-variant-numeric: tabular-nums; }
  .timing { display: grid; grid-template-columns: 1fr auto 1fr; align-items: center; gap: 2px; }
  .timing :global(.nf-menu-item) { justify-content: center; gap: 6px; }
  .timing :global(.nf-menu-item > span) { flex: none; }
  .timing output { min-width: 7.5em; text-align: center; font-size: 0.86rem; font-weight: 600; }
  /* The app's .switch, drawn for a menu row rather than an input. */
  .switch-look { position: relative; flex: none; width: 32px; height: 18px; border-radius: 99px; background: var(--surface-3); transition: background var(--t) var(--ease-out); }
  .switch-look::after { content: ""; position: absolute; top: 3px; left: 3px; width: 12px; height: 12px; border-radius: 50%; background: #fff; box-shadow: var(--shadow-1); transition: transform var(--t) var(--ease-spring); }
  :global(.boost[data-state="checked"]) .switch-look { background: var(--accent); }
  :global(.boost[data-state="checked"]) .switch-look::after { transform: translateX(14px); background: var(--accent-ink); }
  .player :global(.skip-steps) { display: grid; grid-template-columns: repeat(4, 1fr); gap: 2px; }
  .player :global(.skip-steps .nf-menu-item) { justify-content: center; font-variant-numeric: tabular-nums; }
  .player :global(.skip-steps .nf-menu-item[data-state="checked"]) { color: var(--accent); background: var(--surface-2); }
  .player { position: fixed; inset: 0; z-index: 70; background: #000; color: #fff; outline: none; overflow: hidden; overscroll-behavior: contain; view-transition-name: nf-player; }
  /* Firefox's visible viewport can resize before the fixed box catches up to its toolbar. */
  .player:not(.mini, :fullscreen) { bottom: auto; height: 100dvh; }
  /* Lights down: the page dims to black under a curtain, then the picture and its
     controls fade in over it. Lights up runs the other way, the picture first. */
  .theater { position: fixed; inset: 0; z-index: 70; background: #000; pointer-events: none; }
  .theater.down { animation: theater-show var(--theater-dim) var(--ease-in-out) both; }
  .theater.up { animation: theater-hide var(--theater-up) var(--ease-out) var(--theater-out) both; }
  .player.entering { animation: theater-show var(--theater-controls-in) var(--ease-out) var(--theater-controls-after) both; }
  .player.leaving { animation: theater-hide var(--theater-out) var(--ease-in-out) both; }
  @keyframes theater-show { from { opacity: 0; } }
  @keyframes theater-hide { to { opacity: 0; } }
  /* Full size, the page beneath holds still: a drag on the player would otherwise
     scroll it, and on a phone move the browser's toolbar and the player with it. */
  :global(html:has(.player:not(.mini, .leaving))) { overflow: hidden; }
  :global(::view-transition-group(nf-player)) { animation-duration: 340ms; animation-timing-function: var(--ease-out); }
  :global(::view-transition-old(nf-player)), :global(::view-transition-new(nf-player)) { height: 100%; object-fit: cover; }
  .player.idle { cursor: none; }
  .stage { position: absolute; inset: 0; overflow: hidden; }
  .poster-bg { position: absolute; inset: 0; opacity: 0.25; filter: blur(30px) saturate(1.2); transform: scale(1.1); }
  .poster-bg :global(.art) { position: absolute; inset: 0; aspect-ratio: auto; height: 100%; }
  video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; background: transparent; touch-action: none; }
  .cues { position: absolute; z-index: 1; left: 5%; right: 5%; display: grid; justify-items: center; gap: 0.2em; text-align: center; line-height: 1.35; font-weight: 550; white-space: pre-line; pointer-events: none; transition: translate 400ms var(--ease-out); }
  .cues p { margin: 0; }
  .cues span { padding: 0.06em 0.3em; border-radius: 0.18em; background: rgb(0 0 0 / 0.72); box-decoration-break: clone; -webkit-box-decoration-break: clone; }
  .chrome { position: absolute; left: 0; right: 0; z-index: 2; transition: opacity 400ms var(--ease-out), transform 400ms var(--ease-out); }
  .idle .chrome { opacity: 0; pointer-events: none; }
  /* Taps on the shade around the controls reach the picture beneath. */
  .top, .bottom { pointer-events: none; }
  .player:not(.idle) :is(.top, .bottom) > * { pointer-events: auto; }
  .idle .top { transform: translateY(-8px); }
  .idle .bottom { transform: translateY(8px); }
  .top { top: 0; display: flex; align-items: center; gap: 16px; padding: 18px clamp(16px, 3vw, 36px) 60px; background: linear-gradient(rgb(0 0 0 / 0.7), transparent); }
  .title { flex: 1; display: grid; min-width: 0; }
  .title strong { font-size: 1.1rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .title small { display: flex; align-items: center; gap: 8px; color: rgb(255 255 255 / 0.65); font-size: 0.84rem; }
  .info { position: absolute; z-index: 3; top: 76px; left: clamp(16px, 3vw, 36px); width: min(420px, calc(100vw - 32px)); max-height: calc(100% - 220px); overflow: auto; padding: 12px 16px 14px; border-radius: 14px; background: rgb(14 15 19 / 0.82); backdrop-filter: blur(18px); border: 1px solid rgb(255 255 255 / 0.14); box-shadow: var(--shadow-3); font-size: 0.82rem; animation: pop-in 160ms var(--ease-out); }
  .info-head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 6px; }
  .ctl.small { width: 30px; height: 30px; }
  .info dl { display: grid; grid-template-columns: max-content 1fr; gap: 5px 14px; margin: 0; }
  .info dt { color: rgb(255 255 255 / 0.55); }
  .info dd { margin: 0; overflow-wrap: anywhere; }
  .info ul { margin: 0; padding-left: 1.1em; }
  .bottom { bottom: 0; padding: 70px clamp(16px, 3vw, 36px) max(18px, env(safe-area-inset-bottom)); background: linear-gradient(transparent, rgb(0 0 0 / 0.82)); }
  .center { position: absolute; inset: 0; z-index: 1; display: grid; place-items: center; pointer-events: none; }
  .loader { width: 54px; height: 54px; border-radius: 50%; border: 3px solid rgb(255 255 255 / 0.15); border-top-color: #fff; animation: spin 0.9s linear infinite; }
  .flash span { display: grid; place-content: center; justify-items: center; gap: 2px; width: 84px; height: 84px; border-radius: 50%; background: rgb(0 0 0 / 0.45); backdrop-filter: blur(8px); animation: flash 600ms var(--ease-out) forwards; }
  .flash.back { justify-items: start; padding-left: 12%; }
  .flash.ahead { justify-items: end; padding-right: 12%; }
  @keyframes flash { 0% { opacity: 0; transform: scale(0.7); } 25% { opacity: 1; transform: scale(1); } 100% { opacity: 0; transform: scale(1.25); } }
  /* Words take longer to read than an icon, and hold still while they're read, above the middle's buttons. */
  .flash.labelled { place-items: start center; padding-top: 96px; }
  .flash.labelled span { grid-auto-flow: column; gap: 10px; width: auto; height: 56px; padding: 0 22px; border-radius: 99px; animation: flash-label 1400ms var(--ease-out) forwards; }
  .flash.labelled strong { font-size: 1.05rem; font-weight: 600; }
  @keyframes flash-label { 0% { opacity: 0; transform: scale(0.9); } 12%, 70% { opacity: 1; transform: scale(1); } 100% { opacity: 0; } }
  .error { pointer-events: auto; align-content: center; gap: 14px; text-align: center; background: rgb(0 0 0 / 0.6); }
  .error .row { justify-content: center; }

  .scrub { position: relative; height: 22px; display: flex; align-items: center; cursor: pointer; touch-action: none; margin-bottom: 6px; outline: none; }
  .rail { position: relative; width: 100%; height: 4px; border-radius: 9px; background: rgb(255 255 255 / 0.22); transition: height 200ms var(--ease-out); }
  .scrub.active .rail, .scrub:focus-visible .rail { height: 7px; }
  .buffer, .played, .segment-zone { position: absolute; top: 0; bottom: 0; left: 0; border-radius: inherit; }
  .buffer { background: rgb(255 255 255 / 0.3); }
  .played { background: var(--accent); }
  .segment-zone { background: rgb(255 255 255 / 0.18); border-radius: 0; }
  .tick { position: absolute; top: 0; bottom: 0; width: 3px; margin-left: -1.5px; background: rgb(0 0 0 / 0.65); }
  /* The rail is a container so the bubble can clamp to it by its own animated width. */
  .rail { container-type: inline-size; }
  .knob { position: absolute; top: 50%; left: calc(var(--at) * 1%); width: 15px; height: 15px; translate: -50% -50%; overflow: hidden; border-radius: 99px; background: #fff; box-shadow: 0 2px 8px rgb(0 0 0 / 0.5); transform: scale(0); transition: transform 200ms var(--ease-spring); }
  .scrub.active .knob, .scrub:focus-visible .knob { transform: scale(1); }
  /* The seek bubble: the knob grown round a run of skips' total, on the spring, then the label
     fades and it shrinks back on the ease-out. Centred on the playhead, it stays on the rail. */
  .scrub .knob.bubble { width: calc(var(--label) + 20px); height: 30px; transform: scale(1); transition: width var(--t-slow) var(--ease-spring), height var(--t-slow) var(--ease-spring), transform var(--t-slow) var(--ease-spring); }
  .knob:is(.bubble, .settling) { translate: clamp(calc(var(--at) * -1cqw), -50%, calc((100 - var(--at)) * 1cqw - 100%)) -50%; }
  .knob.settling { transition: width var(--t) var(--ease-out) var(--t-fast), height var(--t) var(--ease-out) var(--t-fast), transform var(--t) var(--ease-out) var(--t-fast); }
  .knob .label { position: absolute; top: 50%; left: 50%; translate: -50% -50%; color: var(--bg); font-size: 0.78rem; font-weight: 600; line-height: 1; white-space: nowrap; opacity: 0; transition: opacity var(--t-fast) var(--ease-out); }
  .knob.bubble .label { opacity: 1; transition-delay: 60ms; }
  @media (prefers-reduced-motion: reduce) {
    .knob, .knob .label { transition-delay: 0s !important; }
  }
  .preview { position: absolute; bottom: 30px; translate: -50% 0; display: grid; justify-items: center; gap: 6px; pointer-events: none; animation: pop-in 140ms var(--ease-out); }
  .sprite { display: block; border-radius: 10px; background-repeat: no-repeat; box-shadow: 0 0 0 2px rgb(255 255 255 / 0.9), var(--shadow-3); }
  .preview small { font-size: 0.78rem; color: rgb(255 255 255 / 0.8); max-width: 200px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .preview strong { font-size: 0.86rem; padding: 3px 9px; border-radius: 7px; background: rgb(0 0 0 / 0.7); }

  .controls { display: flex; align-items: center; gap: 4px; }
  .ctl { display: grid; place-items: center; width: 44px; height: 44px; border-radius: 50%; color: rgb(255 255 255 / 0.88); transition: background var(--t), color var(--t), transform var(--t-fast) var(--ease-out); }
  .ctl:hover { background: rgb(255 255 255 / 0.12); color: #fff; }
  .ctl:active { transform: scale(0.9); }
  .ctl.on { color: var(--accent); }
  .ctl.big { width: 50px; height: 50px; }
  .ctl.on { color: var(--accent); }
  .volume { display: flex; align-items: center; }
  .volume :global(.vol-slider) { position: relative; display: flex; align-items: center; width: 0; height: 30px; opacity: 0; overflow: hidden; transition: width 300ms var(--ease-out), opacity 300ms, margin 300ms; touch-action: none; }
  .volume:hover :global(.vol-slider), .volume:focus-within :global(.vol-slider) { width: 96px; opacity: 1; margin: 0 10px 0 2px; overflow: visible; }
  .vol-track { position: relative; width: 100%; height: 4px; border-radius: 9px; background: rgb(255 255 255 / 0.25); }
  .volume :global(.vol-range) { position: absolute; height: 100%; border-radius: inherit; background: #fff; }
  .volume :global(.vol-thumb) { display: block; width: 13px; height: 13px; border-radius: 50%; background: #fff; box-shadow: var(--shadow-1); outline: none; }
  .time { margin-left: 8px; font-size: 0.9rem; font-weight: 550; }
  .time span { color: rgb(255 255 255 / 0.55); }
  .time .ends { margin-left: 12px; }

  .skip-offer { position: absolute; z-index: 3; right: clamp(16px, 3vw, 36px); bottom: 130px; display: inline-flex; align-items: center; gap: 9px; height: 46px; padding: 0 20px; border-radius: 12px; background: rgb(20 20 24 / 0.7); backdrop-filter: blur(16px); border: 1px solid rgb(255 255 255 / 0.25); font-weight: 650; animation: slide-in 420ms var(--ease-spring); transition: background var(--t); }
  .skip-offer:hover { background: #fff; color: #000; }
  @keyframes slide-in { from { opacity: 0; transform: translateX(24px); } }
  .strip { display: flex; gap: 12px; overflow-x: auto; margin: 0 0 14px; padding: 6px 4px 8px; list-style: none; scrollbar-width: none; animation: fade-up 240ms var(--ease-out); }
  .strip li { flex: none; }
  .strip button { display: grid; gap: 2px; width: 208px; text-align: left; color: rgb(255 255 255 / 0.8); border-radius: var(--r-s); outline-offset: 4px; }
  .strip button:hover, .strip button:focus-visible { color: #fff; }
  .strip strong { margin-top: 6px; font-size: 0.86rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .strip small { color: rgb(255 255 255 / 0.55); font-size: 0.76rem; }
  .stop-frame { position: relative; display: block; width: 208px; overflow: hidden; border-radius: var(--r-s); background: rgb(255 255 255 / 0.08); outline: 2px solid transparent; outline-offset: -2px; transition: outline-color var(--t); }
  .strip .here .stop-frame { outline-color: var(--accent); }
  .strip button:hover .stop-frame, .strip button:focus-visible .stop-frame { outline-color: #fff; }
  .stop-frame .sprite { position: absolute; left: 0; top: 0; transform: scale(var(--k)); transform-origin: 0 0; background-repeat: no-repeat; }
  .up-next { position: absolute; z-index: 3; right: clamp(16px, 3vw, 36px); bottom: 130px; display: grid; grid-template-columns: 150px 1fr; gap: 10px 16px; align-items: center; width: min(420px, calc(100vw - 32px)); padding: 14px; border-radius: 18px; background: rgb(18 19 24 / 0.82); backdrop-filter: blur(20px); border: 1px solid rgb(255 255 255 / 0.14); box-shadow: var(--shadow-3); animation: slide-in 460ms var(--ease-spring); }
  .up-next .thumb { position: relative; }
  .up-next svg { position: absolute; right: 8px; bottom: 8px; width: 30px; height: 30px; transform: rotate(-90deg); }
  .up-next circle { fill: rgb(0 0 0 / 0.5); stroke: #fff; stroke-width: 3; stroke-dasharray: 100; transition: stroke-dashoffset 1s linear; }
  .up-next .text { display: grid; gap: 2px; }
  .up-next small { color: rgb(255 255 255 / 0.6); font-size: 0.8rem; }
  .up-next .row { grid-column: 1 / -1; }
  @media (max-width: 600px) {
    .volume, .time span { display: none; }
    .up-next { grid-template-columns: 100px 1fr; }
    .controls { gap: 0; }
    .ctl { width: 40px; height: 40px; }
  }
  .middle { inset: 0; display: none; place-content: center; grid-auto-flow: column; align-items: center; gap: clamp(28px, 10vw, 64px); pointer-events: none; }
  .player:not(.idle) .middle .ctl { pointer-events: auto; }
  .middle .ctl { width: 56px; height: 56px; background: rgb(0 0 0 / 0.3); }
  .middle .play { width: 76px; height: 76px; background: rgb(0 0 0 / 0.45); backdrop-filter: blur(8px); }
  .middle .loader { width: 34px; height: 34px; border-width: 3px; }
  @media (hover: none) {
    .middle { display: grid; }
    .pointer { display: none; }
    .player:not(.idle, .mini) .waiting { display: none; }
  }

  /* A phone held upright: the picture heads a page, its controls inside it,
     and what's playing (an episode's season) scrolls beneath. */
  .player.upright { overflow: hidden auto; background: var(--bg); }
  .upright .stage { position: sticky; top: 0; z-index: 4; width: 100%; aspect-ratio: 16 / 9; overflow: visible; background: #000; }
  .upright .poster-bg { transform: none; clip-path: inset(0); }
  .upright .top { gap: 0; padding: max(4px, env(safe-area-inset-top)) 4px 28px; }
  .upright .top .title, .upright .route { display: none; }
  .upright .top > :first-child { margin-right: auto; }
  .upright .top .icon-btn { width: 40px; height: 40px; background: none; border: 0; box-shadow: none; backdrop-filter: none; }
  .upright .bottom { padding: 28px 4px 4px; }
  .upright .controls { gap: 0; }
  .upright .time { margin-left: 6px; font-size: 0.82rem; }
  .upright .time span { display: inline; }
  /* A phone's row is short: the time gives way, so the estimate, last in it,
     is what's cut, never a button. */
  .upright .controls > * { flex-shrink: 0; }
  .upright .time { flex-shrink: 1; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  /* The scrubber runs along the picture's bottom edge, its knob riding over it. */
  .upright .scrub { position: absolute; left: 0; right: 0; bottom: -10px; height: 20px; margin: 0; }
  .upright .rail { height: 3px; border-radius: 0; }
  .upright .scrub.active .rail { height: 5px; }
  .upright .preview { bottom: 22px; }
  .upright .preview .sprite { display: none; }
  .line-progress { position: absolute; z-index: 1; left: 0; bottom: 0; height: 3px; background: var(--accent); pointer-events: none; opacity: 0; transition: opacity 400ms var(--ease-out); }
  .upright.idle .line-progress { opacity: 1; }
  .upright .middle { gap: 44px; }
  .upright .middle .ctl { width: 44px; height: 44px; }
  .upright .middle .play { width: 58px; height: 58px; }
  .upright .flash span { width: 68px; height: 68px; }
  /* Between the middle row and the bottom bar while they show, low in the picture once they hide. */
  .marker-credit { position: absolute; z-index: 3; right: clamp(16px, 3vw, 36px); bottom: 108px; font-size: 0.72rem; color: rgb(255 255 255 / 0.55); text-shadow: 0 1px 6px rgb(0 0 0 / 0.8); animation: fade-up 420ms var(--ease-out) 200ms both; }
  .marker-credit a { color: rgb(255 255 255 / 0.78); text-decoration: underline; text-decoration-color: rgb(255 255 255 / 0.3); text-underline-offset: 2px; }
  .marker-credit a:hover { color: #fff; }
  .upright .marker-credit { display: none; }
  .upright .skip-offer { right: 10px; bottom: 48px; height: 30px; padding: 0 12px; gap: 6px; border-radius: 9px; font-size: 0.8rem; transition: bottom 400ms var(--ease-out), background var(--t); }
  .upright.idle .skip-offer { bottom: 12px; }
  .details { position: relative; padding-bottom: max(24px, env(safe-area-inset-bottom)); }
  .details .up-next, .details .info { position: static; width: auto; max-height: none; margin: 12px 12px 0; }

  /* Mini player: a card anywhere in the window, placed from its nearest corner
     and kept between the edges however the window changes. */
  .player.mini {
    --edge-t: calc(var(--topbar-h) + 12px); --edge-b: 20px; --edge-l: calc(var(--nav-w) + 20px); --edge-r: 20px;
    --card-w: clamp(240px, var(--mini-w), min(720px, 60vw));
    --dx: clamp(0px, var(--mini-x), max(0px, 100vw - var(--edge-l) - var(--edge-r) - var(--card-w)));
    --dy: clamp(0px, var(--mini-y), max(0px, 100dvh - var(--edge-t) - var(--edge-b) - var(--card-w) * 9 / 16));
    inset: auto; z-index: 60; border-radius: var(--r); box-shadow: var(--shadow-3), 0 0 0 1px var(--line-strong); touch-action: none; width: var(--card-w); aspect-ratio: 16 / 9;
  }
  .player[data-corner^="t"] { top: calc(var(--edge-t) + var(--dy)); }
  .player[data-corner^="b"] { bottom: calc(var(--edge-b) + var(--dy)); }
  .player[data-corner$="l"] { left: calc(var(--edge-l) + var(--dx)); }
  .player[data-corner$="r"] { right: calc(var(--edge-r) + var(--dx)); }
  .mini .poster-bg { display: none; }
  .mini-ui { position: absolute; inset: 0; z-index: 3; cursor: grab; }
  .mini-ui::before { content: ""; position: absolute; inset: 0; background: rgb(0 0 0 / 0.45); }
  .mini-ui::before, .mini-btn, .mini-ui .mini-text, .grip { opacity: 0; transition: opacity var(--t) var(--ease-out); }
  .mini-ui:is(.revealed, :has(:focus-visible))::before, .mini-ui:is(.revealed, :has(:focus-visible)) :is(.mini-btn, .mini-text), .mini-ui.revealed .grip { opacity: 1; }
  .mini-ui:is(.revealed, :has(:focus-visible)) .mini-btn { pointer-events: auto; }
  .mini .waiting .loader { width: 22px; height: 22px; border-width: 2px; }
  .mini-error { color: var(--danger); }
  /* Beside the centred Expand button rather than under it. */
  .mini:has(.mini-ui.revealed, .mini-ui :focus-visible) :is(.waiting, .mini-error) { translate: -42px 0; }
  /* Over the grip, whose enlarged hit area reaches under Play on a phone's small card. */
  .mini-btn { position: absolute; z-index: 3; display: grid; place-items: center; width: 36px; height: 36px; border-radius: 50%; color: #fff; cursor: pointer; pointer-events: none; transition: opacity var(--t) var(--ease-out), transform var(--t-fast) var(--ease-out); }
  .mini-btn:active { transform: scale(0.9); }
  .mini-btn.expand { top: 50%; left: 50%; translate: -50% -50%; width: 44px; height: 44px; }
  .mini-btn.play { top: 14px; left: 14px; }
  .mini-btn.close { top: 14px; right: 14px; }
  .mini-ui .mini-text { position: absolute; left: 14px; right: 14px; bottom: 12px; display: grid; text-shadow: 0 0 2px #000, 0 1px 3px #000; pointer-events: none; }
  .mini-text strong { font-size: 0.86rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mini-text small { color: var(--text); font-size: 0.74rem; }
  .mini-progress { position: absolute; z-index: 1; left: 0; bottom: 0; height: 3px; background: var(--accent); pointer-events: none; }
  /* The corner that points into the window resizes. */
  .grip { position: absolute; z-index: 2; width: 14px; height: 14px; border: 0 solid rgb(255 255 255 / 0.85); }
  .grip::after { content: ""; position: absolute; inset: -8px; }
  [data-corner="br"] .grip { top: 4px; left: 4px; border-width: 2px 0 0 2px; border-top-left-radius: 6px; cursor: nwse-resize; }
  [data-corner="bl"] .grip { top: 4px; right: 4px; border-width: 2px 2px 0 0; border-top-right-radius: 6px; cursor: nesw-resize; }
  [data-corner="tr"] .grip { bottom: 4px; left: 4px; border-width: 0 0 2px 2px; border-bottom-left-radius: 6px; cursor: nesw-resize; }
  [data-corner="tl"] .grip { bottom: 4px; right: 4px; border-width: 0 2px 2px 0; border-bottom-right-radius: 6px; cursor: nwse-resize; }

  /* A phone's card is smaller, clears the navigation bar, and sits nearer the edges. */
  @media (max-width: 759px) {
    .player.mini { --card-w: clamp(160px, var(--mini-w), 60vw); --edge-t: calc(var(--topbar-h) + 8px); --edge-b: calc(76px + env(safe-area-inset-bottom)); --edge-l: 12px; --edge-r: 12px; }
    .mini-btn.play { top: 8px; left: 8px; }
    .mini-btn.close { top: 8px; right: 8px; }
    .mini-ui .mini-text { left: 10px; right: 10px; bottom: 8px; }
    .mini-text small { display: none; }
  }
</style>
