// SPDX-License-Identifier: AGPL-3.0-only
//
// NoFlex's Cast receiver plays what a sender loads, draws our player and reports
// device health. The sender owns sessions, resume and quality; an optional scoped
// grant lets this screen report progress too, when the server is reachable.
// `customData.protocol` says which dialect a sender speaks.

const SUPPORTED_PROTOCOL = 1;
/** Where a sender asks this device what it decodes, and hears how playback goes. */
const NAMESPACE = "urn:x-cast:dev.noflex.cast";
const HEALTH_MS = 5000;
const CHROME_MS = 4000;

const context = cast.framework.CastReceiverContext.getInstance();
const player = context.getPlayerManager();
const messages = cast.framework.messages;
const EventType = cast.framework.events.EventType;

const $ = (id) => document.getElementById(id);
const body = document.body;

/** What the sender loaded, beyond what the media message itself says. */
let loaded = null;
/** The track that just finished, until the next one takes over from it. */
let ended = null;

// Phosphor's play and pause, filled.
const PLAY = "M240,128a15.74,15.74,0,0,1-7.6,13.51L88.32,229.65a16,16,0,0,1-16.2.3A15.86,15.86,0,0,1,64,216.13V39.87a15.86,15.86,0,0,1,8.12-13.82,16,16,0,0,1,16.2.3L232.4,114.49A15.74,15.74,0,0,1,240,128Z";
const PAUSE = "M216,48V208a16,16,0,0,1-16,16H160a16,16,0,0,1-16-16V48a16,16,0,0,1,16-16h40A16,16,0,0,1,216,48ZM96,32H56A16,16,0,0,0,40,48V208a16,16,0,0,0,16,16H96a16,16,0,0,0,16-16V48A16,16,0,0,0,96,32Z";

// ---- what the device decodes ------------------------------------------------

function capabilities() {
  return context.getDeviceCapabilities() || {};
}

/**
 * One question of the web client's own probe (`MediaQuestion` in
 * lib/ts/codecSupport.ts), put to this device's `canDisplayType`.
 */
function answer(question) {
  const caps = capabilities();
  const codecs = question.codecs || "";
  if (question.hdr === "pq-dynamic") return false;
  if (question.hdr && caps.is_hdr_supported === false) return false;
  if (/^(dvh1|dvhe|dav1|dvav)\./.test(codecs) && caps.is_dv_supported === false) return false;
  // canDisplayType has no channel count: Dolby is passed to the TV whole, the rest decode to 5.1 at most.
  if (question.channels && question.channels > (codecs === "ec-3" ? 8 : 6)) return false;
  try {
    return context.canDisplayType(question.mime, codecs || undefined, question.width, question.height, question.framerate);
  } catch {
    return false;
  }
}

// ---- drawing ------------------------------------------------------------------

function timecode(seconds) {
  const total = Math.max(0, Math.floor(seconds || 0));
  const h = Math.floor(total / 3600), m = Math.floor((total % 3600) / 60), s = total % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}` : `${m}:${String(s).padStart(2, "0")}`;
}

/** Source time: a linear transcode's zero is `offsetMs` into the title. */
const offset = () => (loaded && loaded.offsetMs ? loaded.offsetMs / 1000 : 0);
const length = () => (loaded && loaded.durationMs ? loaded.durationMs / 1000 : player.getDurationSec() || 0);

const CODEC = { H264: "H.264", H265: "HEVC", AV1: "AV1", VP9: "VP9", AAC: "AAC", AC3: "AC-3", EAC3: "E-AC-3", OPUS: "Opus", FLAC: "FLAC", TRUEHD: "TrueHD", DTS: "DTS" };
const RANGE = { HDR10: "HDR10", HDR10_PLUS: "HDR10+", HLG: "HLG", DOVI: "Dolby Vision", DOVI_WITH_HDR10: "Dolby Vision", DOVI_WITH_SDR: "Dolby Vision", DOVI_WITH_HLG: "Dolby Vision", DOVI_WITH_EL: "Dolby Vision" };

/** The 16:9 frame a picture fits, as lib/ts/quality.ts frameLabel names it: 3840×1600 scope is 4K. */
function frame(width, height) {
  if (!width || !height) return null;
  const frames = [["360p", 640, 360], ["480p", 854, 480], ["576p", 1024, 576], ["720p", 1280, 720], ["1080p", 1920, 1080], ["1440p", 2560, 1440], ["4K", 3840, 2160], ["8K", 7680, 4320]];
  const found = frames.find(([, w, h]) => width * 20 <= w * 21 && height * 20 <= h * 21);
  return found ? found[0] : "8K";
}

/** The chips under the title: how it's reaching the screen, and what it looks like. */
function badges() {
  const stream = loaded && loaded.stream;
  if (!stream) return [];
  const target = stream.target || {};
  const chips = [];
  if (stream.adaptive) chips.push({ text: `Auto${loaded.level ? ` · ${loaded.level}` : ""}`, accent: true });
  else if (stream.encodes) chips.push({ text: stream.quality ? `Transcoding · ${stream.quality}` : "Transcoding" });
  else chips.push({ text: stream.route === "OPTIMIZED" ? "Optimized" : "Original", accent: true });
  const size = frame(target.width, target.height);
  if (size && !stream.adaptive) chips.push({ text: size });
  if (RANGE[target.videoRange]) chips.push({ text: RANGE[target.videoRange] });
  if (target.videoCodec) chips.push({ text: CODEC[target.videoCodec] || target.videoCodec });
  if (target.audioCodec) chips.push({ text: [CODEC[target.audioCodec] || target.audioCodec, target.audioChannels > 2 ? `${target.audioChannels === 8 ? "7.1" : target.audioChannels === 6 ? "5.1" : `${target.audioChannels} ch`}` : null].filter(Boolean).join(" ") });
  return chips;
}

/** Whether `media` is a music track rather than something with a picture. */
function isMusic(media) {
  const metadata = (media && media.metadata) || {};
  return metadata.metadataType === messages.MetadataType.MUSIC_TRACK || !!(media && media.customData && media.customData.music);
}

let coverTimer;
function drawNowPlaying(media = player.getMediaInformation()) {
  const metadata = (media && media.metadata) || {};
  const music = isMusic(media);
  body.classList.toggle("music", music);
  $("title").textContent = metadata.title || "";
  $("subtitle").textContent = music
    ? [metadata.artist || metadata.albumArtist, metadata.albumName].filter(Boolean).join(" · ")
    : metadata.subtitle || "";
  const poster = metadata.images && metadata.images[0] && metadata.images[0].url;
  if (music) {
    const cover = $("cover");
    if ((poster || "") !== (cover.getAttribute("src") || "")) {
      const frame = document.querySelector(".cover");
      frame.classList.add("changing");
      clearTimeout(coverTimer);
      coverTimer = setTimeout(() => {
        if (poster) cover.src = poster; else cover.removeAttribute("src");
        frame.classList.remove("changing");
      }, 240);
    }
  }
  if (poster) $("poster").src = poster; else $("poster").removeAttribute("src");
  const backdrop = (loaded && loaded.backdrop) || poster;
  if (backdrop) $("backdrop").src = backdrop; else $("backdrop").removeAttribute("src");
  $("badges").replaceChildren(...badges().map((chip) => {
    const item = document.createElement("li");
    item.textContent = chip.text;
    if (chip.accent) item.className = "accent";
    return item;
  }));
}

function drawTime() {
  const now = offset() + (player.getCurrentTimeSec() || 0);
  const total = length();
  $("position").textContent = timecode(now);
  $("duration").textContent = timecode(total);
  $("played").style.width = total ? `${Math.min(100, (now / total) * 100)}%` : "0";
  placeBubble(now);
  const ranges = mediaElement.buffered;
  const end = ranges.length ? offset() + ranges.end(ranges.length - 1) : 0;
  $("buffered").style.width = total ? `${Math.min(100, (end / total) * 100)}%` : "0";
}

let chromeTimer;
/** Bring the controls up; while playing they leave again after a moment. */
function showChrome() {
  body.classList.add("chrome-on");
  showProgressWarning();
  clearTimeout(chromeTimer);
  if (player.getPlayerState() === messages.PlayerState.PLAYING) {
    chromeTimer = setTimeout(() => body.classList.remove("chrome-on"), CHROME_MS);
  }
}

function pulse(path) {
  $("pulse-glyph").setAttribute("d", path);
  const element = document.querySelector(".pulse");
  element.classList.remove("on");
  void element.offsetWidth;
  element.classList.add("on");
}

let noticeTimer;
let noticeOwner = null;
const warnedWorks = new Set();
function notice(text, owner = "sender") {
  if (owner === "sender" && noticeOwner && noticeOwner !== "sender") return;
  const element = $("notice");
  element.textContent = text;
  element.classList.add("on");
  element.classList.toggle("warning", owner !== "sender");
  noticeOwner = owner;
  clearTimeout(noticeTimer);
  noticeTimer = setTimeout(() => {
    element.classList.remove("on", "warning");
    noticeOwner = null;
    showProgressWarning();
  }, 5000);
}

function clearProgressWarning(load) {
  load.warningPending = false;
  if (noticeOwner !== load) return;
  clearTimeout(noticeTimer);
  $("notice").classList.remove("on", "warning");
  $("notice").textContent = "";
  noticeOwner = null;
}

function showProgressWarning() {
  const state = player.getPlayerState();
  if (!loaded || !loaded.warningPending || !loaded.reportingStarted || !loaded.started || buffering ||
      !body.classList.contains("chrome-on") ||
      (state !== messages.PlayerState.PLAYING && state !== messages.PlayerState.PAUSED)) return;
  loaded.warningPending = false;
  if (loaded.warningShown || (loaded.workId && warnedWorks.has(loaded.workId))) return;
  loaded.warningShown = true;
  if (loaded.workId) warnedWorks.add(loaded.workId);
  notice("This screen can’t save your place on its own. Keep NoFlex open on your phone or computer.", loaded);
}

const rate = (bps) => (bps ? `${(bps / 1e6).toFixed(bps >= 1e7 ? 0 : 1)} Mb/s` : "—");

function drawStats() {
  if (!body.classList.contains("stats-on")) return;
  const stream = (loaded && loaded.stream) || {};
  const stats = player.getStats() || {};
  const source = stream.source || {};
  const target = stream.target || {};
  const video = (s) => [CODEC[s.videoCodec] || s.videoCodec, s.width && `${s.width}×${s.height}`, RANGE[s.videoRange]].filter(Boolean).join(" · ") || "—";
  const audio = (s) => [CODEC[s.audioCodec] || s.audioCodec, s.audioChannels && `${s.audioChannels} ch`].filter(Boolean).join(" · ") || "—";
  const rows = [
    ["Mode", stream.mode || "—"],
    ...(stream.reasons && stream.reasons.length ? [["Why", stream.reasons.join("; ")]] : []),
    ["Video", video(source) === video(target) ? video(target) : `${video(source)} → ${video(target)}`],
    ["Audio", audio(source) === audio(target) ? audio(target) : `${audio(source)} → ${audio(target)}`],
    ...(stream.encoder ? [["Encoder", `${stream.encoder}${stream.hardware ? " (hardware)" : ""}`]] : []),
    ["Playing", stats.width ? `${stats.width}×${stats.height} at ${rate(stats.streamBandwidth)}` : "—"],
    ["Bandwidth", rate(stats.estimatedBandwidth)],
    ["Dropped", stats.decodedFrames ? `${stats.droppedFrames || 0} / ${stats.decodedFrames}` : "—"],
    ["Buffering", `${(stats.bufferingTime || 0).toFixed(1)} s`],
  ];
  $("stats").replaceChildren(...rows.flatMap(([term, value]) => {
    const dt = document.createElement("dt");
    dt.textContent = term;
    const dd = document.createElement("dd");
    dd.textContent = value;
    return [dt, dd];
  }));
}

function toggleStats(show) {
  body.classList.toggle("stats-on", show ?? !body.classList.contains("stats-on"));
  drawStats();
}

function drawState() {
  const state = player.getPlayerState();
  const idle = state === messages.PlayerState.IDLE && !loaded;
  if (loaded && noticeOwner === loaded && state === messages.PlayerState.BUFFERING) clearProgressWarning(loaded);
  body.classList.toggle("idle", idle);
  body.classList.toggle("loading", !!loaded && !loaded.started);
  body.classList.toggle("waiting", state === messages.PlayerState.BUFFERING || (!!loaded && state === messages.PlayerState.IDLE));
  $("toggle-glyph").setAttribute("d", state === messages.PlayerState.PAUSED ? PLAY : PAUSE);
  $("toggle").setAttribute("aria-label", state === messages.PlayerState.PAUSED ? "Play" : "Pause");
  if (state === messages.PlayerState.PAUSED || state === messages.PlayerState.BUFFERING) showChrome();
  else if (state === messages.PlayerState.PLAYING) showChrome();
  else if (idle) body.classList.remove("chrome-on");
}

// ---- telling the sender how it's going -------------------------------------

let buffering = false;
function health(kind) {
  const stats = player.getStats() || {};
  context.sendCustomMessage(NAMESPACE, undefined, {
    type: "health",
    kind,
    buffering,
    seeking: body.classList.contains("seeking"),
    estimatedBandwidthBps: stats.estimatedBandwidth || null,
    streamBandwidthBps: stats.streamBandwidth || null,
    width: stats.width || null,
    height: stats.height || null,
    droppedFrames: stats.droppedFrames || 0,
    decodedFrames: stats.decodedFrames || 0,
  });
}

// ---- best-effort source progress --------------------------------------------

let progressReports = Promise.resolve();

function progressGrant(value) {
  if (!value || typeof value.token !== "string" || !value.token || typeof value.url !== "string") return null;
  try {
    const url = new URL(value.url);
    if (!/^https?:$/.test(url.protocol) || url.username || url.password) return null;
    return { url: url.href, token: value.token, pending: null, busy: false };
  } catch {
    return null;
  }
}

function captureProgress(load, allowZero = false) {
  if (!load || load !== loaded || !load.reportingStarted || load.ended) return;
  const state = player.getPlayerState();
  if (state !== messages.PlayerState.PLAYING && state !== messages.PlayerState.PAUSED) return;
  const seconds = player.getCurrentTimeSec();
  // CAF can briefly report zero before resuming or while tearing down media.
  if (!Number.isFinite(seconds) || seconds < 0 || (seconds === 0 && !allowZero)) return;
  const position = Math.round((load.offsetMs || 0) + seconds * 1000);
  if (Number.isFinite(position) && position >= 0) load.lastPositionMs = Math.min(2147483647, position);
  const duration = load.durationMs || (load.offsetMs || 0) + player.getDurationSec() * 1000;
  if (Number.isFinite(duration) && duration > 0) load.lastDurationMs = duration;
}

function reportProgress(load, state) {
  const grant = load && load.progress;
  if (!grant || !load.reportingStarted || load.lastPositionMs === null) return;
  grant.pending = { positionMs: load.lastPositionMs, state };
  if (!grant.busy) {
    grant.busy = true;
    // Keep replacement reports behind the old title's final attempt.
    progressReports = progressReports.then(() => sendProgress(load, grant));
  }
}

async function sendProgress(load, grant) {
  while (grant.pending) {
    const sample = grant.pending;
    grant.pending = null;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 8000);
    let reporting = false;
    try {
      const response = await fetch(grant.url, {
        method: "POST",
        mode: "cors",
        credentials: "omit",
        referrerPolicy: "no-referrer",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          query: "mutation ReceiverProgress($token:String!,$positionMs:Int!,$state:PlaybackState!){reportPlaybackProgress(token:$token,positionMs:$positionMs,state:$state){positionMs}}",
          variables: { token: grant.token, ...sample },
        }),
        signal: controller.signal,
        keepalive: true,
      });
      const result = await response.json();
      reporting = response.ok && !result.errors?.length && Number.isFinite(result.data?.reportPlaybackProgress?.positionMs);
    } catch {
      // Mixed content, local-network policy and CORS may all leave reporting to the sender.
    } finally {
      clearTimeout(timeout);
    }
    if (loaded === load && !load.ended) {
      if (reporting) clearProgressWarning(load);
      else {
        load.warningPending = true;
        showProgressWarning();
      }
      try { context.sendCustomMessage(NAMESPACE, undefined, { type: "progress", reporting }); } catch {}
    }
  }
  grant.busy = false;
  if (load.ended) {
    grant.token = null;
    grant.url = null;
  }
}

function playbackProgress(event) {
  if (!loaded || !loaded.started || loaded.ended) return;
  const state = event?.type === EventType.PAUSE ? messages.PlayerState.PAUSED
    : event?.type === EventType.PLAYING ? messages.PlayerState.PLAYING : player.getPlayerState();
  if (state !== messages.PlayerState.PLAYING && state !== messages.PlayerState.PAUSED) return;
  loaded.reportingStarted = true;
  captureProgress(loaded);
  const progressState = state === messages.PlayerState.PAUSED ? "PAUSED" : "PLAYING";
  if (loaded.progressState !== progressState) {
    loaded.progressState = progressState;
    reportProgress(loaded, progressState);
  }
  showProgressWarning();
}

function finishProgress(load, natural = false) {
  if (!load || load.ended) return;
  if (natural && load.reportingStarted && load.lastDurationMs > 0) {
    load.lastPositionMs = Math.min(2147483647, Math.round(load.lastDurationMs));
  }
  reportProgress(load, "STOPPED");
  load.ended = true;
  clearProgressWarning(load);
  const grant = load.progress;
  load.progress = null;
  if (grant && !grant.busy) {
    grant.token = null;
    grant.url = null;
  }
}

// ---- the seek bubble ----------------------------------------------------------
// The playhead grows into a pill counting a run of the viewer's skips here, as on the
// web and the TV. A sender's seeks don't count. The rule and the label are
// lib/ts/player.ts's (skipRun, skipLabel), copied, as this script isn't bundled with it.

const SKIP_RUN_MS = 1200;
// receiver.css's .bubble.settling: the label's fade (--t-fast), then the shrink (--t).
const SETTLE_MS = 140 + 240;
let run = null;
let runTimer;
let settleTimer;

function skipLabel(total) {
  if (!total) return "0";
  const size = Math.abs(total);
  return (total > 0 ? "+" : "\u2212") + (size >= 60 ? timecode(size) : String(size));
}

/** Where the bubble sits, in source seconds. */
function placeBubble(at) {
  const total = length();
  $("bubble").style.setProperty("--at", total ? String(Math.min(100, Math.max(0, (at / total) * 100))) : "0");
}

function countSkip(seconds, target) {
  const now = Date.now();
  run = run && now - run.at < SKIP_RUN_MS ? { total: run.total + seconds, at: now } : { total: seconds, at: now };
  const bubble = $("bubble");
  const label = $("bubble-label");
  label.textContent = skipLabel(run.total);
  bubble.style.setProperty("--label", `${label.offsetWidth}px`);
  bubble.classList.remove("settling");
  bubble.classList.add("on");
  placeBubble(offset() + target);
  clearTimeout(runTimer);
  clearTimeout(settleTimer);
  runTimer = setTimeout(() => {
    run = null;
    bubble.classList.replace("on", "settling");
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    settleTimer = setTimeout(() => bubble.classList.remove("settling"), still ? 0 : SETTLE_MS);
  }, SKIP_RUN_MS);
}

// ---- steering from the device itself ----------------------------------------

/** The viewer's own skips, from the D-pad or the touch buttons. */
function seekBy(seconds) {
  const now = player.getCurrentTimeSec() || 0;
  const target = Math.max(0, now + seconds);
  if (loaded) loaded.zeroSeek = target === 0;
  player.seek(target);
  countSkip(seconds, target);
  pulse(seconds > 0 ? $("forward").querySelector("path").getAttribute("d") : $("back").querySelector("path").getAttribute("d"));
  showChrome();
}

function togglePlay() {
  if (player.getPlayerState() === messages.PlayerState.PAUSED) { player.play(); pulse(PLAY); }
  else { player.pause(); pulse(PAUSE); }
  showChrome();
}

$("toggle").addEventListener("click", togglePlay);
$("back").addEventListener("click", () => seekBy(-10));
$("forward").addEventListener("click", () => seekBy(10));
$("previous").addEventListener("click", () => jump(-1));
$("next").addEventListener("click", () => jump(1));
document.addEventListener("pointerdown", (event) => { if (!event.target.closest("button")) showChrome(); });
// A TV with Cast built in can hand its remote's D-pad to the page.
document.addEventListener("keydown", (event) => {
  if (!loaded) return;
  const handled = {
    Enter: togglePlay, " ": togglePlay, MediaPlayPause: togglePlay,
    ArrowLeft: () => (body.classList.contains("music") ? jump(-1) : seekBy(-10)),
    ArrowRight: () => (body.classList.contains("music") ? jump(1) : seekBy(10)),
    MediaTrackPrevious: () => jump(-1), MediaTrackNext: () => jump(1),
    ArrowUp: () => toggleStats(), ArrowDown: showChrome,
  }[event.key];
  if (!handled) return;
  event.preventDefault();
  handled();
});

// ---- the player -------------------------------------------------------------

/** How long before a track ends the next one starts loading. */
const QUEUE_PRELOAD_S = 20;

// ---- music's sound -------------------------------------------------------------
// Music can go through Web Audio: the element's source, then the fades, the
// leveling gain, the equalizer's preamp and ten bands, and a limiter that
// engages only when a raised peak needs it, as the web's `$music/output` graph
// has it:
//
//   element ─ fade ─ level ─ preamp ─ 31 Hz … 16 kHz ─ limiter ─ trim ─ out
//
// The constants and rules are copies of lib/ts/music's (eq.ts's bands, output.ts's
// limiter, leveling.ts's ceiling, fades.ts's equal-power curves), as this
// script isn't bundled with them: change them together.
//
// An element routed into Web Audio stays routed for good, and Web Audio can't
// pass Dolby through to a TV, so the graph is built only once a track needs it
// (a boost or the equalizer); until then the element's own volume levels down
// and fades. A film after that gets a fresh element (`freshElement`).

const EQ_BANDS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
const EQ_Q = Math.SQRT2;
const EQ_RANGE_DB = 12;
const CEILING_DB = -1;
const LIMIT = { threshold: CEILING_DB, knee: 0, ratio: 20, attack: 0.001, release: 0.12 };
/** Steps of gain slide over about this long, so nothing clicks. */
const GLIDE_S = 0.015;
/** How often a fade's level is worked out while one runs. */
const FADE_TICK_MS = 25;

const dbToGain = (db) => 10 ** (db / 20);
const clampDb = (db) => Math.min(EQ_RANGE_DB, Math.max(-EQ_RANGE_DB, Number.isFinite(db) ? db : 0));
/** The makeup gain the spec's compressor adds by itself, which the trim takes away again. */
const makeupDb = (threshold, ratio) => -0.6 * (threshold + (0 - threshold) / ratio);

/** A sender's equalizer, in range: `{enabled, preampDb, gains}`, flat when absent. */
function equalizerOf(eq) {
  return {
    enabled: !!(eq && eq.enabled),
    preampDb: clampDb(eq && eq.preampDb),
    gains: EQ_BANDS.map((_, index) => clampDb(eq && Array.isArray(eq.gains) ? eq.gains[index] : 0)),
  };
}

const shapes = (eq) => eq.enabled && (eq.preampDb !== 0 || eq.gains.some((gain) => gain !== 0));

/** One peaking filter's gain at `frequency`, dB (RBJ cookbook, as Web Audio's BiquadFilterNode). */
function peakingDb(centre, gainDb, frequency, sampleRate) {
  if (gainDb === 0) return 0;
  const a = 10 ** (gainDb / 40);
  const w0 = (2 * Math.PI * Math.min(centre, sampleRate / 2)) / sampleRate;
  const alpha = Math.sin(w0) / (2 * EQ_Q);
  const b0 = 1 + alpha * a, b1 = -2 * Math.cos(w0), b2 = 1 - alpha * a;
  const a0 = 1 + alpha / a, a1 = -2 * Math.cos(w0), a2 = 1 - alpha / a;
  const w = (2 * Math.PI * frequency) / sampleRate;
  const cos1 = Math.cos(w), cos2 = Math.cos(2 * w), sin1 = Math.sin(w), sin2 = Math.sin(2 * w);
  const nr = b0 + b1 * cos1 + b2 * cos2, ni = -(b1 * sin1 + b2 * sin2);
  const dr = a0 + a1 * cos1 + a2 * cos2, di = -(a1 * sin1 + a2 * sin2);
  return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
}

/** The loudest the equalizer makes any frequency, dB, from 20 Hz to 20 kHz. */
function maxBoostDb(eq, sampleRate = 48000) {
  if (!eq.enabled) return 0;
  let most = -Infinity;
  for (let index = 0; index < 96; index++) {
    const frequency = 20 * 1000 ** (index / 95);
    most = Math.max(most, eq.preampDb + EQ_BANDS.reduce((sum, band, at) => sum + peakingDb(band, eq.gains[at], frequency, sampleRate), 0));
  }
  return most;
}

/** Whether leveling and the equalizer raise a peak past the ceiling; an unknown peak raised at all does. */
function needsLimiter(gainDb, peakDb, eq) {
  const boost = Math.max(0, maxBoostDb(eq));
  return Number.isFinite(peakDb) ? peakDb + boost > CEILING_DB : gainDb + boost > 0;
}

const sound = {
  /** Whether what's loaded is music, which alone is leveled, equalized and faded. */
  music: false,
  /** Whether the music's server lets this page read it (`readableFrom`), as Web Audio must. */
  readable: false,
  gainDb: 0,
  /** The track's true peak after `gainDb`, dBTP; null when unknown. */
  peakDb: null,
  eq: equalizerOf(null),
  /** The fades' level now, 0–1. */
  fade: 1,
  /** The Web Audio graph, once a track has needed it; `building` while its clock starts. */
  graph: null,
  building: false,
};

const readableOrigins = new Map();
/**
 * Whether `url`'s server answers this page's reads (CORS, and no mixed content
 * in the way). A media element asked for CORS fails outright where it isn't,
 * so without it music plays as before, by the element's volume alone. A
 * server found unreadable is asked again at the next load.
 */
function readableFrom(url) {
  let origin;
  try { origin = new URL(url).origin; } catch { return Promise.resolve(false); }
  if (!readableOrigins.has(origin)) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 3000);
    const asked = fetch(`${origin}/graphql`, { mode: "cors", credentials: "omit", referrerPolicy: "no-referrer", signal: controller.signal })
      .then(() => true, () => false)
      .then((readable) => {
        clearTimeout(timer);
        if (!readable) readableOrigins.delete(origin);
        return readable;
      });
    readableOrigins.set(origin, asked);
  }
  return readableOrigins.get(origin);
}

/** The element CAF plays into: `freshElement` can replace it. */
let mediaElement = $("media");

/**
 * Start the graph on the media element. Only once the context's clock runs:
 * an element routed into a context that never starts plays nothing.
 */
async function buildGraph() {
  if (sound.graph || sound.building || typeof AudioContext === "undefined") return;
  sound.building = true;
  const element = mediaElement;
  try {
    const context = new AudioContext({ latencyHint: "playback" });
    await context.resume();
    if (context.state !== "running" || element !== mediaElement) { void context.close(); return; }
    const source = context.createMediaElementSource(element);
    const fade = context.createGain();
    const level = context.createGain();
    const preamp = context.createGain();
    const bands = EQ_BANDS.map((frequency) => {
      const filter = context.createBiquadFilter();
      filter.type = "peaking";
      filter.frequency.value = frequency;
      filter.Q.value = EQ_Q;
      filter.gain.value = 0;
      return filter;
    });
    const limiter = context.createDynamicsCompressor();
    const trim = context.createGain();
    let node = fade;
    for (const next of [level, preamp, ...bands, limiter, trim]) node = node.connect(next);
    trim.connect(context.destination);
    sound.graph = { context, element, source, fade, level, preamp, bands, limiter, trim, limiting: null, through: null };
    applySound();
  } catch (cause) {
    console.warn("music plays without Web Audio:", cause);
  } finally {
    sound.building = false;
  }
}

/** Route the element through the music chain, or (`through`, for a film) straight out with every channel. */
function routeGraph(graph, through) {
  if (graph.through === through) return;
  graph.through = through;
  graph.source.disconnect();
  const out = graph.context.destination;
  if (through) {
    out.channelCount = out.maxChannelCount;
    out.channelInterpretation = "discrete";
    graph.source.connect(out);
  } else {
    out.channelCount = 2;
    out.channelInterpretation = "speakers";
    graph.source.connect(graph.fade);
  }
}

function setLimiter(graph, on) {
  if (graph.limiting === on) return;
  graph.limiting = on;
  const limiter = graph.limiter;
  // Ratio 1 squeezes nothing, so the spec adds no makeup gain for the trim to take back.
  limiter.threshold.value = on ? LIMIT.threshold : 0;
  limiter.ratio.value = on ? LIMIT.ratio : 1;
  limiter.knee.value = LIMIT.knee;
  limiter.attack.value = LIMIT.attack;
  limiter.release.value = LIMIT.release;
  graph.trim.gain.value = on ? dbToGain(-makeupDb(LIMIT.threshold, LIMIT.ratio)) : 1;
}

/** Play what `sound` says: through the graph where there is one, else by the element's volume. */
function applySound() {
  if (sound.music && sound.readable && !sound.graph && (sound.gainDb > 0 || shapes(sound.eq))) void buildGraph();
  const graph = sound.graph && sound.graph.element === mediaElement ? sound.graph : null;
  if (!graph) {
    // An element's volume stops at 1: a boost waits for the graph.
    mediaElement.volume = sound.music ? Math.min(1, dbToGain(Math.min(0, sound.gainDb))) * sound.fade : 1;
    return;
  }
  mediaElement.volume = 1;
  routeGraph(graph, !sound.music);
  if (!sound.music) return;
  const now = graph.context.currentTime;
  graph.fade.gain.setTargetAtTime(sound.fade, now, GLIDE_S);
  graph.level.gain.setTargetAtTime(dbToGain(sound.gainDb), now, GLIDE_S);
  graph.preamp.gain.setTargetAtTime(dbToGain(sound.eq.enabled ? sound.eq.preampDb : 0), now, GLIDE_S);
  graph.bands.forEach((band, index) => band.gain.setTargetAtTime(sound.eq.enabled ? sound.eq.gains[index] : 0, now, GLIDE_S));
  setLimiter(graph, needsLimiter(sound.gainDb, sound.peakDb, sound.eq));
}

/**
 * Give CAF a fresh element for a film, so it plays as if music never went
 * through Web Audio (multichannel, Dolby passed through), or for music Web
 * Audio can't read, which it would silence. CAF takes a new
 * element only while nothing is loaded, so which one it used is settled
 * once the film loads (`settleElement`).
 */
let freshCandidate = null;
/** A film's LOAD is replacing music: its element may be swapped as the music unloads. */
let filmPending = false;
function freshElement() {
  if (!sound.graph || freshCandidate || sound.graph.element !== mediaElement) return;
  const fresh = mediaElement.cloneNode(false);
  fresh.removeAttribute("src");
  fresh.removeAttribute("crossorigin");
  fresh.id = "";
  mediaElement.before(fresh);
  freshCandidate = fresh;
  player.setMediaElement(fresh);
}

function settleElement() {
  const fresh = freshCandidate;
  if (!fresh) return;
  freshCandidate = null;
  if (!fresh.currentSrc) { fresh.remove(); return; }
  const graph = sound.graph;
  mediaElement.remove();
  fresh.id = "media";
  mediaElement = fresh;
  sound.graph = null;
  if (graph) void graph.context.close();
  applySound();
}

// ---- sweet fades -----------------------------------------------------------------
// The server plans each handover (`musicTransition`) and the sender sends the
// plan with the incoming track (`customData.transition`, `after` naming the
// item before it). CAF plays a queue on one element and starts an item only
// once the one before has gone, so two tracks never overlap here: the outgoing
// track fades on the plan and stops at `outgoingEndMs` (its trailing silence
// skipped), then the incoming one starts at `incomingStartMs` and fades in.
// The fades follow the element's own clock, so a pause, a seek or a stall
// holds them where they are.

/** The plan from `load`'s track to the item after it, once that item is queued. */
function planOut(load) {
  const queue = player.getQueueManager && player.getQueueManager();
  if (!queue || load.itemId == null) return null;
  const items = queue.getItems() || [];
  const index = queue.getCurrentItemIndex();
  const next = Number.isInteger(index) ? items[index + 1] : null;
  const plan = next && next.media && next.media.customData && next.media.customData.transition;
  return plan && plan.mode === "SWEET" && plan.after === load.itemId ? plan : null;
}

/** Where the fades put the level at `ms` into `load`'s track, 0–1. */
function fadeAt(load, ms) {
  let level = 1;
  const into = load.transitionIn;
  if (into && into.fadeInMs > 0 && ms < into.incomingStartMs + into.fadeInMs) {
    const along = Math.min(1, Math.max(0, (ms - into.incomingStartMs) / into.fadeInMs));
    level *= Math.sin((along * Math.PI) / 2);
  }
  const out = load.transitionOut;
  if (out && ms >= out.fadeOutStartMs && out.outgoingEndMs > out.fadeOutStartMs) {
    const along = Math.min(1, (ms - out.fadeOutStartMs) / (out.outgoingEndMs - out.fadeOutStartMs));
    level *= Math.cos((along * Math.PI) / 2);
  }
  return level;
}

let fadeTimer;
/** Follow the fades while music plays, often only while one is near. */
function followFades() {
  clearTimeout(fadeTimer);
  const load = loaded;
  if (!load || !sound.music) {
    if (sound.fade !== 1) { sound.fade = 1; applySound(); }
    return;
  }
  if (load.started && !load.handover) load.transitionOut = planOut(load);
  const ms = (player.getCurrentTimeSec() || 0) * 1000;
  const level = load.started ? fadeAt(load, ms) : 0;
  if (Math.abs(level - sound.fade) > 0.001) { sound.fade = level; applySound(); }
  const out = load.transitionOut;
  const lengthMs = (player.getDurationSec() || 0) * 1000;
  if (out && !load.handover && load.started && ms >= out.outgoingEndMs - FADE_TICK_MS && lengthMs - out.outgoingEndMs > 250) {
    // The rest is silence: on to the next track now.
    load.handover = true;
    const request = new messages.QueueUpdateRequestData();
    request.jump = 1;
    player.sendLocalMediaRequest(request);
  }
  const into = load.transitionIn;
  const near = (into && ms < into.incomingStartMs + into.fadeInMs + 500) || (out && ms > out.fadeOutStartMs - 1500);
  fadeTimer = setTimeout(followFades, near ? FADE_TICK_MS : 500);
}

/** Begin `load`'s track where the plan into it says, silent until its fade-in starts. */
function enterTrack(load) {
  const into = load.transitionIn;
  if (!into) return;
  sound.fade = into.fadeInMs > 0 ? 0 : 1;
  applySound();
  if (into.incomingStartMs > 200) player.seek(into.incomingStartMs / 1000);
}

/**
 * Take `media` as what's playing: its customData says what to draw and how to
 * report it. A queue's next track arrives without a LOAD of its own, so this
 * runs again as each one starts.
 */
function adopt(media, resumeSeconds, previous = null) {
  const data = media.customData || {};
  const offsetMs = Number.isFinite(data.offsetMs) ? Math.max(0, data.offsetMs) : 0;
  const resumeMs = Number.isFinite(resumeSeconds) ? Math.max(0, resumeSeconds * 1000) : 0;
  loaded = {
    contentId: media.contentId || media.contentUrl || null,
    offsetMs, durationMs: data.durationMs || null, backdrop: data.backdrop || null,
    stream: data.stream || null, level: null, started: false, workId: data.workId || null,
    progress: progressGrant(data.progress), reportingStarted: false,
    lastPositionMs: Math.min(2147483647, Math.round(offsetMs + resumeMs)),
    lastDurationMs: data.durationMs || null, ended: false, warningPending: false, warningShown: false,
    itemId: data.itemId ?? null, handover: false, endedNaturally: false, transitionOut: null,
    // Reached by playing on from the track the plan starts at, not by a jump.
    transitionIn: previous && previous.endedNaturally && data.transition && data.transition.mode === "SWEET" &&
      data.transition.after === previous.itemId ? data.transition : null,
  };
  // Loudness leveling, from the sender: the track's gain, and its peak for the limiter.
  sound.music = isMusic(media);
  sound.gainDb = Number.isFinite(data.gainDb) ? data.gainDb : 0;
  sound.peakDb = Number.isFinite(data.peakDb) ? data.peakDb : null;
  sound.fade = 1;
  applySound();
  followFades();
}

/** Whether a loaded queue has a track after this one. */
function queueContinues() {
  const queue = player.getQueueManager && player.getQueueManager();
  if (!queue) return false;
  const items = queue.getItems() || [];
  const index = queue.getCurrentItemIndex();
  return Number.isInteger(index) && index >= 0 && index < items.length - 1;
}

/** Move through a loaded queue, as a smart display's own buttons do. */
function jump(by) {
  const request = new messages.QueueUpdateRequestData();
  request.jump = by;
  player.sendLocalMediaRequest(request);
  pulse($(by > 0 ? "next" : "previous").querySelector("path").getAttribute("d"));
  showChrome();
}

player.setMessageInterceptor(messages.MessageType.LOAD, (request) => {
  const media = request.media;
  if (!media) return request;
  const music = isMusic(media);
  return (music ? readableFrom(media.contentId || media.contentUrl) : Promise.resolve(false)).then((readable) => {
    sound.readable = readable;
    return intercept(request, media, music);
  });
});

function intercept(request, media, music) {
  const data = media.customData || {};
  if (data.protocol !== undefined && data.protocol > SUPPORTED_PROTOCOL) {
    // A newer sender than this receiver: play what it asked, as the media message alone says.
    console.warn("sender speaks protocol", data.protocol, "; this receiver speaks", SUPPORTED_PROTOCOL);
  }
  captureProgress(loaded);
  finishProgress(loaded);
  // The listener's equalizer comes with the load and with each change (`equalizer` messages).
  if (music) sound.eq = equalizerOf(data.eq);
  // A film, or music Web Audio can't read, needs an element that isn't routed into it.
  if (!music || !sound.readable) {
    if (player.getPlayerState() === messages.PlayerState.IDLE) freshElement();
    else filmPending = !!sound.graph;
  }
  // Web Audio hears only what the server lets this page read; set before the source is.
  if (music && sound.readable) mediaElement.crossOrigin = "anonymous"; else mediaElement.removeAttribute("crossorigin");
  adopt(media, request.currentTime);
  // A growing transcode is still a film, not a live stream: seeking and the timeline must work.
  media.streamType = messages.StreamType.BUFFERED;
  // A queue of tracks: each preloads before the one before it ends, so they run on near gapless.
  for (const item of (request.queueData && request.queueData.items) || []) {
    if (item.media) item.media.streamType = messages.StreamType.BUFFERED;
    if (!Number.isFinite(item.preloadTime)) item.preloadTime = QUEUE_PRELOAD_S;
  }
  if (/mpegurl/i.test(media.contentType || "") && data.stream) {
    const fmp4 = data.stream.container === "fmp4";
    media.hlsSegmentFormat = fmp4 ? messages.HlsSegmentFormat.FMP4 : messages.HlsSegmentFormat.TS;
    media.hlsVideoSegmentFormat = fmp4 ? messages.HlsVideoSegmentFormat.FMP4 : messages.HlsVideoSegmentFormat.MPEG2_TS;
  }
  drawNowPlaying(media);
  drawState();
  return request;
}

player.setMessageInterceptor(messages.MessageType.SEEK, (request) => {
  if (loaded) loaded.zeroSeek = request.currentTime === 0;
  return request;
});

player.addEventListener(EventType.PLAYER_LOAD_COMPLETE, () => {
  const media = player.getMediaInformation();
  const id = media && (media.contentId || media.contentUrl || null);
  settleElement();
  if (media && (!loaded || loaded.contentId !== id)) {
    // The queue moved on by itself: the next track is a playback of its own.
    const previous = loaded || ended;
    captureProgress(loaded);
    finishProgress(loaded);
    adopt(media, 0, previous);
    enterTrack(loaded);
  }
  ended = null;
  if (loaded) loaded.started = true;
  followFades();
  playbackProgress();
  drawNowPlaying();
  drawState();
  health("loaded");
});
player.addEventListener(EventType.ERROR, settleElement);
player.addEventListener(EventType.BUFFERING, (event) => {
  buffering = event.isBuffering;
  drawState();
  health(buffering ? "stalled" : "resumed");
});
player.addEventListener(EventType.SEEKING, () => { body.classList.add("seeking"); showChrome(); });
player.addEventListener(EventType.SEEKED, () => {
  body.classList.remove("seeking");
  captureProgress(loaded, loaded?.zeroSeek === true);
  if (loaded) {
    loaded.zeroSeek = false;
    reportProgress(loaded, player.getPlayerState() === messages.PlayerState.PAUSED ? "PAUSED" : "PLAYING");
  }
  drawTime();
});
player.addEventListener(EventType.BITRATE_CHANGED, (event) => {
  if (!loaded) return;
  const stats = player.getStats() || {};
  loaded.level = frame(stats.width, stats.height);
  drawNowPlaying();
  health("switched");
  void event;
});
player.addEventListener([EventType.PLAY, EventType.PAUSE, EventType.PLAYING, EventType.ENDED, EventType.MEDIA_FINISHED], drawState);
player.addEventListener([EventType.PLAYING, EventType.PAUSE], playbackProgress);
player.addEventListener(EventType.MEDIA_FINISHED, (event) => {
  if (filmPending && event.endedReason === cast.framework.events.EndedReason.INTERRUPTED) freshElement();
  filmPending = false;
  // LOAD installs the replacement before CAF finishes interrupting the old media.
  if (loaded && !loaded.started && event.endedReason === cast.framework.events.EndedReason.INTERRUPTED) return;
  if (loaded && loaded.reportingStarted && Number.isFinite(event.currentMediaTime) && event.currentMediaTime > 0) {
    loaded.lastPositionMs = Math.min(2147483647, Math.round(loaded.offsetMs + event.currentMediaTime * 1000));
  }
  // A sweet fade's handover skips only the track's trailing silence: it ends as if played out.
  const natural = event.endedReason === cast.framework.events.EndedReason.END_OF_STREAM || !!(loaded && loaded.handover);
  finishProgress(loaded, natural);
  if (loaded) loaded.endedNaturally = natural;
  ended = loaded;
  // A queue with more to play keeps the screen as it is until the next track takes it.
  if (!(natural && queueContinues())) loaded = null;
  followFades();
  drawState();
});

setInterval(() => {
  if (!loaded) return;
  captureProgress(loaded);
  drawTime();
  drawStats();
}, 1000);
setInterval(() => {
  if (loaded && player.getPlayerState() === messages.PlayerState.PLAYING) health("tick");
}, HEALTH_MS);
setInterval(() => {
  const state = player.getPlayerState();
  if (loaded && (state === messages.PlayerState.PLAYING || state === messages.PlayerState.PAUSED)) {
    captureProgress(loaded);
    reportProgress(loaded, state === messages.PlayerState.PAUSED ? "PAUSED" : "PLAYING");
  }
}, 15000);

function flushProgress() {
  captureProgress(loaded);
  finishProgress(loaded);
}
window.addEventListener("pagehide", flushProgress);
window.addEventListener("beforeunload", flushProgress);
context.addEventListener(cast.framework.system.EventType.SHUTDOWN, flushProgress);

context.addCustomMessageListener(NAMESPACE, (event) => {
  const message = event.data || {};
  if (message.type === "capabilities") {
    // The web client's own walk, run here: one message for any sender, rather than a round trip per step.
    NoFlexCodecs.probeElsewhere(async (questions) => questions.map(answer), capabilities().is_hdr_supported === true).then(
      (profile) => context.sendCustomMessage(NAMESPACE, event.senderId, { type: "capabilities", id: message.id, capabilities: profile }),
      (cause) => context.sendCustomMessage(NAMESPACE, event.senderId, { type: "capabilities", id: message.id, error: String(cause) }),
    );
  } else if (message.type === "stats") {
    toggleStats(message.show);
  } else if (message.type === "notice" && message.text) {
    notice(String(message.text));
  } else if (message.type === "equalizer") {
    sound.eq = equalizerOf(message.eq);
    applySound();
  }
});

context.addEventListener(cast.framework.system.EventType.READY, () => {
  body.classList.toggle("touchscreen", capabilities().touch_input_supported === true);
});

const options = new cast.framework.CastReceiverOptions();
options.customNamespaces = { [NAMESPACE]: cast.framework.system.MessageType.JSON };
// Our own player draws the controls, so a smart display mustn't expect Google's.
options.uiConfig = { touchScreenOptimizedApp: true };
// Shaka adapts along a ladder and estimates bandwidth, which Auto needs.
options.useShakaForHls = true;
options.playbackConfig = new cast.framework.PlaybackConfig();
// A transcode starts a little behind the sender's request, so give it room before it pauses.
options.playbackConfig.autoResumeDuration = 5;
// The server encodes a segment when it's asked for, and holds the request for up to 45 s.
options.playbackConfig.shakaConfig = {
  streaming: { retryParameters: { timeout: 50000, maxAttempts: 4 } },
  abr: { defaultBandwidthEstimate: 20000000 },
};
options.disableIdleTimeout = false;
options.maxInactivity = 3600;
context.start(options);
