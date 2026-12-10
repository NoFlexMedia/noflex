// SPDX-License-Identifier: AGPL-3.0-only
//
// Google Cast from the sending side, for a browser that can load Google's sender
// script (Chrome, when the server's `cast_sdk` admits it). A session on a Cast
// device shows up beside the viewer's own devices as one more place to play,
// and is steered from the same bar. The receiver (cast/receiver) only plays: this
// resolves the title, opens the playback session, resumes from the viewer's
// place and reports progress, for as long as the session lasts.

import { CachePolicy, MarkPlayedStore, MusicTransitionStore, PlayQueuePositionStore, PlayQueueStore, ReportProgressStore, StartCastMusicSessionStore, TrackEditionsStore, TrackFilesStore, WorkDetailStore } from "$houdini";
import type { ClientCapabilities } from "$codecs";
import { AutoQuality, decodeChoice, encodeChoice, frameLabel, sameChoice, sessionQuality, type QualityChoice, type StreamQuality } from "$quality";
import { castCapabilities } from "$lib/castProfile.js";
import { connect, type Control, type RemoteDevice } from "$lib/connect.svelte.js";
import { request, writeUserData } from "$lib/graphql.js";
import { pickImage } from "$lib/images.js";
import { qualityChoice, rememberQuality, resolvePlayable, setDialogueBoost, startSession, stopSession, subtitleFor, type PlaybackDecision } from "$lib/playback.svelte.js";
import { app } from "$lib/session.svelte.js";
import { activeGraphqlUrl, mediaUrl } from "$lib/tokens.js";
import { subtitleLabel } from "$tracks";
import { PLAN_LABELS, TRANSCODE_REACH } from "$player";
import { toast } from "$lib/ui.svelte.js";
import { albumTitle, coverOf } from "$lib/music/covers.svelte.js";
import { musicSettings } from "$lib/music/settings.svelte.js";
import { inAlbumOrder, level } from "$music/leveling";
import type { Equalizer } from "$music/eq";
import type { TransitionPlan } from "$music/fades";
import { deviceWindow, toInsert } from "$music/order";

const SDK = "https://www.gstatic.com/cast/sdk/libs/sender/1.0/cast_framework.js?loadCastFramework=1";
const DEFAULT_RECEIVER = "CC1AD845";
/** Google's Default Media Receiver until a published NoFlex receiver's id is built in. */
const APP_ID = (import.meta.env.VITE_CAST_APP_ID as string | undefined) || DEFAULT_RECEIVER;
/** Where NoFlex's receiver answers what its device decodes (cast/receiver). */
const NAMESPACE = "urn:x-cast:dev.noflex.cast";
/** The dialect `cast/receiver` is told this sender speaks. */
const PROTOCOL = 1;
const REPORT_MS = 15_000;
// A transcode's seek past what it has produced restarts it at the target, as the player does.

const sdk = () => window as any;
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** What this sender loaded, which the Cast device doesn't know. */
interface Loaded {
  work: any;
  mediaFileId: string;
  editionId: string;
  sessionId: string;
  transcode: boolean;
  /** Source time of the stream's zero. */
  offsetMs: number;
  /** The real length, as a growing transcode doesn't know it. */
  durationMs: number | null;
  quality: QualityChoice;
  /** Auto moved this title off the original because it struggled. */
  leftOriginal: boolean;
  /** The stream is a ladder the receiver adapts along. */
  adaptive: boolean;
  /** The original file, for Auto to weigh the connection against. */
  source: PlaybackDecision["source"] | null;
}


/** How many of a music queue's items the device holds ahead at once; more are inserted as it plays on. */
const MUSIC_WINDOW = 10;
/** How often the device's place goes to the server's queue, and what the server added is looked for. */
const MUSIC_BEAT_MS = 10_000;
/** What a Cast device plays from a progressive file, best first (as the app's `castAudioFormats`). */
const CAST_AUDIO = [
  { container: "FLAC", codecs: ["FLAC"] },
  { container: "MP3", codecs: ["MP3"] },
  { container: "M4A", codecs: ["AAC"] },
  { container: "OGG", codecs: ["OPUS", "VORBIS"] },
  { container: "WAV", codecs: ["PCM"] },
];
const CAST_CONTENT: Record<string, string> = { FLAC: "audio/flac", MP3: "audio/mpeg", M4A: "audio/mp4", ADTS: "audio/aac", OGG: "audio/ogg", WAV: "audio/wav" };

/** One queue entry as the music player keeps it (`QueueItem`). */
interface QueueEntry { itemId: number; origin: string; hidden?: boolean; track: any }
/** A queue sent to the device: the server's queue stays the truth, and the device's place in it is told back. */
interface MusicOnCast {
  queueId: string;
  title: string;
  /** The server's item ids the device was given, in order. */
  loaded: number[];
  tracks: Map<number, { work: any; durationMs: number | null; fileId: string }>;
  sessions: string[];
  /** The server's item the device is on. */
  current: number | null;
  following: boolean;
  /** The device took the load; before that, no media on it means nothing yet, not the end. */
  started: boolean;
}

/** A Chromecast can't reach this browser's own loopback address. */
const loopback = () => /^(localhost|127\.|\[?::1\]?$)/.test(location.hostname);
const absolute = (url: string) => new URL(mediaUrl(url), location.origin).href;

/** A text track's URL with the viewer's shift applied by the server, as the receiver can't shift cues. */
function shifted(url: string, offsetMs: number): string {
  const track = new URL(absolute(url));
  if (offsetMs) track.searchParams.set("offsetMs", String(offsetMs));
  return track.href;
}

async function playlistReady(url: string): Promise<void> {
  for (let attempt = 0; attempt < 40; attempt++) {
    try { if ((await fetch(url)).ok) return; } catch { /* the encoder isn't there yet */ }
    await sleep(500);
  }
  throw new Error("The stream didn’t start in time.");
}

class Cast {
  /** Whether the sender script loaded and Cast devices are on the network. */
  nearby = $state(false);
  /** The ladder the title on the device is offered at, for the quality menu. */
  qualities = $state<StreamQuality[]>([]);
  choice = $state<QualityChoice>({ kind: "original" });
  /** The receiver is showing its stream info panel. */
  statsOnTv = $state(false);
  #auto = new AutoQuality();
  /** The receiver's latest report on playback. */
  #health: { estimatedBandwidthBps?: number | null } | null = null;
  #progressReportedAt = 0;
  #switching = false;
  #loaded: Loaded | null = null;
  #remote: any = null;
  #controller: any = null;
  #beat: ReturnType<typeof setInterval> | undefined;
  #last: "PLAYING" | "PAUSED" | null = null;
  /** Where the device last said it was, for when it stops saying: an idle or lost device reads 0. */
  #heardMs = 0;
  #awaitingPosition = false;
  /** The server session of a title being taken up, so it's tried once. */
  #adopting: string | null = null;
  #started = false;
  /** A title being started, which the Cast device hasn't answered for yet. */
  #preparing: { work: any; positionMs: number } | null = null;
  /** What each device decodes, probed once per page. */
  #profiles = new Map<string, Promise<ClientCapabilities>>();
  #replies = new Map<number, (message: any) => void>();
  #nextMessage = 0;
  #music: MusicOnCast | null = null;
  #musicBeat: ReturnType<typeof setInterval> | undefined;

  /** Load Google's script once, if the server admits it. Returns the disposer. */
  run(): () => void {
    if (!app.server?.castSdk || this.#started) return () => {};
    this.#started = true;
    sdk().__onGCastApiAvailable = (available: boolean) => { if (available) this.#init(); };
    const script = document.createElement("script");
    script.src = SDK;
    script.async = true;
    document.head.append(script);
    return () => { void this.#finish(false); connect.external = []; };
  }

  #init(): void {
    const { cast, chrome } = sdk();
    const context = cast.framework.CastContext.getInstance();
    context.setOptions({
      receiverApplicationId: APP_ID,
      autoJoinPolicy: chrome.cast.AutoJoinPolicy.ORIGIN_SCOPED,
      resumeSavedSession: true,
    });
    this.#remote = new cast.framework.RemotePlayer();
    this.#controller = new cast.framework.RemotePlayerController(this.#remote);
    this.#controller.addEventListener(cast.framework.RemotePlayerEventType.ANY_CHANGE, () => this.#publish());
    context.addEventListener(cast.framework.CastContextEventType.CAST_STATE_CHANGED, (event: any) => {
      this.nearby = event.castState !== cast.framework.CastState.NO_DEVICES_AVAILABLE;
    });
    context.addEventListener(cast.framework.CastContextEventType.SESSION_STATE_CHANGED, (event: any) => {
      const { SessionState } = cast.framework;
      if (event.sessionState === SessionState.SESSION_STARTED || event.sessionState === SessionState.SESSION_RESUMED) {
        const session = this.#session();
        const device = session?.getCastDevice();
        if (device && event.sessionState === SessionState.SESSION_STARTED) connect.setTarget(this.#id(device));
        if (session && APP_ID !== DEFAULT_RECEIVER) {
          session.addMessageListener(NAMESPACE, (_namespace: string, data: string) => {
            if (session !== this.#session()) return;
            try {
              const message = JSON.parse(data);
              if (message.type === "health") this.#onHealth(message);
              else if (message.type === "progress") this.#onProgress(message.reporting === true);
              else this.#replies.get(message.id)?.(message);
            } catch { /* not ours to read */ }
          });
          // Probe while the viewer picks a title, so loading doesn't wait on it.
          void this.#profile(session);
        }
      }
      if (event.sessionState === SessionState.SESSION_ENDED) { void this.#finish(false); void this.#finishMusic(false); }
      this.#publish();
    });
    setInterval(() => this.#steer(), 1000);
    connect.routes.set("cast", { cast: (work, options) => this.load(work, options), control: (device, action, positionMs, item, volume) => this.control(device, action, positionMs, item, volume) });
    this.nearby = context.getCastState() !== cast.framework.CastState.NO_DEVICES_AVAILABLE;
    this.#publish();
  }

  #session(): any { return sdk().cast.framework.CastContext.getInstance().getCurrentSession(); }

  #onProgress(reporting: boolean): void {
    const suppressed = this.#progressReportedAt !== 0;
    this.#progressReportedAt = reporting && this.#loaded ? Date.now() : 0;
    if (!reporting && suppressed && this.#remote?.isMediaLoaded) {
      this.#report(this.#remote.isPaused ? "PAUSED" : "PLAYING");
    }
  }

  #onHealth(health: any): void {
    this.#health = health;
    if (health.kind === "loaded") this.#auto.settle();
    else if (health.kind === "stalled" && !health.seeking) this.#auto.stalled();
    else if (health.kind === "resumed") this.#auto.resumed();
  }

  /** Auto moves between the original and the ladder; along the ladder, the receiver adapts. */
  #steer(): void {
    const loaded = this.#loaded;
    if (!loaded || this.#switching || loaded.quality.kind !== "auto" || this.#remote?.isPaused) return;
    if (!loaded.adaptive && !loaded.leftOriginal && this.#auto.struggling()) {
      this.#auto.leftOriginal();
      void this.#reload({ leftOriginal: true }, "Lowered the quality to keep up with the connection");
    } else if (loaded.adaptive && loaded.leftOriginal && this.#auto.recovered(this.#health?.estimatedBandwidthBps, loaded.source?.bitrateBps)) {
      void this.#reload({ leftOriginal: false }, "Back to the original quality");
    }
  }

  /** Load what's playing again from where it is, at another quality. */
  async #reload(change: { quality?: QualityChoice; leftOriginal?: boolean }, notice?: string): Promise<void> {
    const loaded = this.#loaded;
    if (!loaded) return;
    this.#switching = true;
    try {
      const done = await this.load(loaded.work, { editionId: loaded.editionId, mediaFileId: loaded.mediaFileId, positionMs: this.#positionMs(), quality: change.quality ?? loaded.quality, leftOriginal: change.leftOriginal ?? false });
      if (done && notice) {
        toast(notice);
        this.#session()?.sendMessage(NAMESPACE, { type: "notice", text: notice }).catch(() => {});
      }
    } finally {
      this.#switching = false;
    }
  }

  /** Play what's on the device at `choice` from now on, as this browser does. */
  setQuality(choice: QualityChoice): void {
    rememberQuality(choice);
    if (this.#loaded && !sameChoice(choice, this.#loaded.quality)) void this.#reload({ quality: choice });
  }

  /** Turn dialogue boost on or off, and play what's on the device again with it: the receiver can't shape sound. */
  async setDialogueBoost(on: boolean): Promise<void> {
    await setDialogueBoost(on);
    const loaded = this.#loaded;
    if (loaded && app.playbackPrefs.dialogueBoost === on) void this.#reload({ leftOriginal: loaded.leftOriginal });
  }

  /** Show or hide the receiver's stream info panel. */
  showStats(show: boolean): void {
    this.statsOnTv = show;
    this.#session()?.sendMessage(NAMESPACE, { type: "stats", show }).catch(() => {});
  }

  /** Send the receiver `message` and wait for its reply. */
  #ask(session: any, message: object, timeoutMs: number): Promise<any> {
    const id = ++this.#nextMessage;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.#replies.delete(id); reject(new Error("The Cast device didn’t answer.")); }, timeoutMs);
      this.#replies.set(id, (reply) => { clearTimeout(timer); this.#replies.delete(id); resolve(reply); });
      session.sendMessage(NAMESPACE, { ...message, id }).catch((cause: unknown) => { clearTimeout(timer); this.#replies.delete(id); reject(cause); });
    });
  }

  /** What the session's device decodes: NoFlex's receiver probes itself; Google's is looked up by model. */
  #profile(session: any): Promise<ClientCapabilities> {
    const device = session.getCastDevice();
    const id = this.#id(device);
    const fallback = () => castCapabilities(device.modelName ?? "");
    if (APP_ID === DEFAULT_RECEIVER) return Promise.resolve(fallback());
    let profile = this.#profiles.get(id);
    if (!profile) {
      profile = this.#ask(session, { type: "capabilities" }, 10_000)
        .then((reply) => {
          if (!reply.capabilities) throw new Error(reply.error ?? "no capabilities");
          return reply.capabilities as ClientCapabilities;
        })
        .catch((cause) => {
          console.warn("Cast device probe failed; going by its model", cause);
          this.#profiles.delete(id);
          return fallback();
        });
      this.#profiles.set(id, profile);
    }
    return profile;
  }
  #id(device: any): string { return `cast:${device.friendlyName}`; }

  /** Source time now, in milliseconds. */
  #positionMs(): number {
    const loaded = this.#loaded;
    const seconds = this.#remote?.currentTime;
    if (!Number.isFinite(seconds) || seconds < 0 || (seconds === 0 && this.#awaitingPosition)) return this.#heardMs;
    if (seconds > 0) this.#awaitingPosition = false;
    return Math.max(0, Math.round((loaded?.offsetMs ?? 0) + seconds * 1000));
  }

  /** Tell the shared list what the Cast device is doing. */
  #publish(): void {
    const device = this.#session()?.getCastDevice();
    if (!device) {
      connect.external = [];
      if (connect.targetId?.startsWith("cast:")) connect.setTarget(null);
      return;
    }
    const remote = this.#remote;
    if (this.#music) { this.#publishMusic(device); return; }
    const loaded = this.#loaded;
    const state = remote.playerState as string | null;
    const live = loaded && remote.isMediaLoaded && state && state !== "IDLE";
    const preparing = !live ? this.#preparing : null;
    if (live) this.#heardMs = this.#positionMs();
    // A title this browser or the app cast before, found as the session resumes: take it up.
    if (!loaded && !this.#preparing && remote.isMediaLoaded) void this.#adopt(remote.mediaInfo);
    // A finished or stopped title leaves the device idle; what it was is then ours to close out.
    if (loaded && !live && state === "IDLE" && !remote.isMediaLoaded) {
      void this.#finish(this.#session()?.getMediaSession?.()?.idleReason === "FINISHED");
    }
    if (live) {
      const now = state === "PAUSED" ? "PAUSED" : "PLAYING";
      if (now !== this.#last) { this.#last = now; this.#report(now); }
    }
    connect.external = [{
      online: true,
      // The model says what it is, as a TV with Cast built in reports its own.
      device: { id: this.#id(device), name: device.friendlyName, client: [device.modelName, "Chromecast"].filter(Boolean).join(" · ") },
      playback: live ? {
        state: state === "PLAYING" ? "PLAYING" : state === "PAUSED" ? "PAUSED" : "BUFFERING",
        positionMs: this.#positionMs(),
        durationMs: loaded.durationMs ?? (remote.duration ? Math.round(remote.duration * 1000) : null),
        work: loaded.work,
      } : preparing ? { state: "BUFFERING", positionMs: preparing.positionMs, durationMs: null, work: preparing.work } : null,
      heardAt: Date.now(),
      via: "cast",
    } as unknown as RemoteDevice];
  }

  #report(state: "PLAYING" | "PAUSED" | "STOPPED"): void {
    const loaded = this.#loaded;
    if (!loaded?.work?.id) return;
    if (state !== "STOPPED" && this.#progressReportedAt && Date.now() - this.#progressReportedAt < 30_000) return;
    this.#progressReportedAt = 0;
    const position = state !== "STOPPED" && this.#remote?.isMediaLoaded ? this.#positionMs() : this.#heardMs;
    request(new ReportProgressStore(), { id: loaded.work.id, position, state })
      .then((data) => {
        if (this.#loaded === loaded || (state === "STOPPED" && !this.#loaded)) writeUserData(loaded.work.id, data.reportProgress);
      }, () => {});
  }

  /** Take up a title cast before this page loaded, from what its load request carried. */
  async #adopt(info: any): Promise<void> {
    const custom = info?.customData;
    const sender = custom?.sender;
    // Someone else's, or a linked server's, which this browser doesn't reach.
    if (!sender?.sessionId || sender.user !== app.viewer?.id || sender.server || this.#adopting === sender.sessionId) return;
    this.#adopting = sender.sessionId;
    try {
      const detail = await request(new WorkDetailStore(), { id: custom.workId }, { policy: CachePolicy.NetworkOnly });
      if (!detail.work || this.#loaded || this.#preparing || !this.#remote?.isMediaLoaded) return;
      const quality = decodeChoice(sender.quality, qualityChoice());
      this.#progressReportedAt = 0;
      this.#awaitingPosition = false;
      this.#loaded = {
        work: detail.work, mediaFileId: sender.mediaFileId, editionId: sender.editionId, sessionId: sender.sessionId,
        transcode: !!sender.transcode, offsetMs: custom.offsetMs ?? 0, durationMs: custom.durationMs ?? null,
        quality, leftOriginal: !!sender.leftOriginal, adaptive: !!custom.stream?.adaptive, source: custom.stream?.source ?? null,
      };
      this.qualities = sender.qualities ?? [];
      this.choice = quality;
      this.#auto = new AutoQuality();
      this.#auto.settle();
      this.#last = null;
      this.#startBeat();
      this.#publish();
    } catch {
      // Not ours to take up after all; it plays on regardless.
    }
  }

  #startBeat(): void {
    clearInterval(this.#beat);
    this.#beat = setInterval(() => {
      if (this.#last && (this.#last === "PLAYING" || this.#progressReportedAt)) this.#report(this.#last);
    }, REPORT_MS);
  }

  /** End what was playing: its last position, its watched mark if it ran out, and its server session. */
  async #finish(ended: boolean): Promise<void> {
    const loaded = this.#loaded;
    this.#progressReportedAt = 0;
    if (!loaded) return;
    if (ended && loaded.durationMs) this.#heardMs = loaded.durationMs;
    this.#report("STOPPED");
    this.#loaded = null;
    this.#last = null;
    this.qualities = [];
    clearInterval(this.#beat);
    if (ended) request(new MarkPlayedStore(), { id: loaded.work.id }).then((data) => writeUserData(loaded.work.id, data.markPlayed), () => {});
    await stopSession(loaded.sessionId);
  }

  /** Start `work` on the device in this session, from the viewer's place unless told otherwise. */
  async load(work: { id: string; title?: string }, options: { editionId?: string; mediaFileId?: string; positionMs?: number; quality?: QualityChoice; leftOriginal?: boolean } = {}): Promise<boolean> {
    const session = this.#session();
    if (!session) return false;
    if (loopback()) {
      toast("Open NoFlex at this server’s network address, not localhost, to cast: a Cast device couldn’t reach this one.", "error");
      return false;
    }
    const { chrome } = sdk();
    try {
      const profile = await this.#profile(session);
      const playable = await resolvePlayable(work, options, profile);
      const quality = options.quality ?? qualityChoice();
      const leftOriginal = options.leftOriginal ?? false;
      const same = this.#loaded?.mediaFileId === playable.mediaFileId;
      // Leaving the original asks for less than it; only the session that played it knows its rate.
      const original = same ? this.#loaded?.source ?? null : null;
      if (!same) this.#auto = new AutoQuality();
      // The receiver buffers while it loads, which is no sign of struggling.
      this.#auto.settle();
      const qualities = same ? this.qualities : [];
      await this.#finish(false);
      await this.#finishMusic(false);
      // From here the bar shows it loading, through opening the session and the encoder's first segments.
      this.#preparing = { work: playable.detail.work ?? work, positionMs: playable.resume };
      this.#publish();
      const progressUrl = new URL(activeGraphqlUrl(), location.origin).href;
      const stream = await startSession(playable.mediaFileId, playable.burnedSubtitle, playable.resume, playable.audioStream, profile, sessionQuality(quality, original, leftOriginal), !!app.playbackPrefs.dialogueBoost);
      const url = absolute(stream.url);
      const transcode = stream.route === "TRANSCODE";
      if (stream.route !== "DIRECT") await playlistReady(url);

      const detail = playable.detail.work ?? work;
      const info = new chrome.cast.media.MediaInfo(url, stream.route === "DIRECT" ? (/webm/.test(stream.decision?.source?.container ?? "") ? "video/webm" : "video/mp4") : "application/x-mpegURL");
      info.streamType = chrome.cast.media.StreamType.BUFFERED;
      // Google's own receiver takes HLS segments for MPEG-TS unless told; ours sets this too.
      if (stream.route !== "DIRECT" && stream.decision?.target.container === "fmp4") {
        info.hlsSegmentFormat = chrome.cast.media.HlsSegmentFormat.FMP4;
        info.hlsVideoSegmentFormat = chrome.cast.media.HlsVideoSegmentFormat.FMP4;
      }
      info.metadata = new chrome.cast.media.GenericMediaMetadata();
      info.metadata.title = detail.title;
      info.metadata.subtitle = subtitleFor(detail);
      const poster = pickImage(detail.images, "poster");
      if (poster) info.metadata.images = [new chrome.cast.Image(absolute(poster))];
      const backdrop = pickImage(detail.images, "backdrop");
      const subtitles = stream.subtitles ?? [];
      info.tracks = subtitles.map((item, position) => {
        const track = new chrome.cast.media.Track(position + 1, chrome.cast.media.TrackType.TEXT);
        track.trackContentId = shifted(item.url, item.offsetMs);
        track.trackContentType = "text/vtt";
        track.subtype = chrome.cast.media.TextTrackType.SUBTITLES;
        track.name = subtitleLabel(item, item.index);
        track.language = item.language ?? undefined;
        return track;
      });
      const runtime = (playable.edition?.runtimeMs ?? detail.runtimeMs ?? 0) || null;
      const offsetMs = transcode ? (stream.startPositionMs ?? 0) : 0;
      const decision = stream.decision;
      // The ladder is the whole of it on the first session; a capped one offers less.
      const ladder = qualities.length ? qualities : stream.qualities ?? [];
      const pinned = quality.kind === "pinned" ? ladder.find((step) => step.bitrateBps === quality.bitrateBps)?.label : null;
      info.customData = {
        protocol: PROTOCOL,
        ...(stream.progressToken != null ? { progress: { url: progressUrl, token: stream.progressToken } } : {}),
        workId: detail.id,
        offsetMs,
        durationMs: runtime,
        backdrop: backdrop ? absolute(backdrop) : null,
        stream: decision ? {
          route: stream.route,
          adaptive: !!stream.adaptive,
          container: decision.target.container,
          encodes: decision.plan === "TRANSCODE_VIDEO" || decision.plan === "TRANSCODE",
          mode: PLAN_LABELS[decision.plan] ?? decision.plan,
          reasons: decision.reasons.map((reason) => reason.description),
          source: decision.source,
          target: decision.target,
          encoder: decision.encoder ?? null,
          hardware: decision.hardware,
          quality: pinned ?? frameLabel(decision.target.width, decision.target.height),
        } : null,
        // What a sender needs to take this up should this one close: the device keeps it with the media.
        sender: {
          user: app.viewer?.id ?? null,
          server: null,
          sessionId: stream.sessionId,
          mediaFileId: playable.mediaFileId,
          editionId: playable.edition.id,
          transcode,
          quality: encodeChoice(quality),
          leftOriginal,
          qualities: ladder,
        },
      };
      const request_ = new chrome.cast.media.LoadRequest(info);
      request_.autoplay = true;
      // A linear transcode starts at the resume point; a file or an on-demand playlist seeks to it.
      request_.currentTime = Math.max(0, playable.resume - offsetMs) / 1000;
      const chosen = subtitles.findIndex((item) => item.index === playable.subtitleIndex);
      if (chosen >= 0) request_.activeTrackIds = [chosen + 1];

      this.#loaded = {
        work: detail, mediaFileId: playable.mediaFileId, editionId: playable.edition.id, sessionId: stream.sessionId,
        transcode, offsetMs, durationMs: runtime,
        quality, leftOriginal, adaptive: !!stream.adaptive, source: decision?.source ?? null,
      };
      this.qualities = ladder;
      this.choice = quality;
      this.#heardMs = playable.resume;
      this.#awaitingPosition = true;
      await session.loadMedia(request_);
      this.#preparing = null;
      this.#startBeat();
      this.#publish();
      return true;
    } catch (cause) {
      this.#preparing = null;
      void this.#finish(false);
      this.#publish();
      toast(typeof cause === "string" ? `That Cast device couldn’t play this (${cause}).` : cause instanceof Error ? cause.message : "That Cast device couldn’t play this.", "error");
      return false;
    }
  }

  /** Steer the title on the Cast device. `item` is the queue item `SKIP_TO` plays, `volume` what `SET_VOLUME` sets. */
  async control(device: RemoteDevice, action: Control, positionMs?: number, item?: number, volume?: number): Promise<void> {
    if (this.#music) { this.#controlMusic(action, positionMs, item, volume); return; }
    const loaded = this.#loaded;
    const controller = this.#controller;
    if (!loaded || !controller) return;
    if (action === "STOP") {
      this.#heardMs = this.#positionMs();
      controller.stop();
      await this.#finish(false);
      this.#publish();
      return;
    }
    if (action === "SEEK" && positionMs !== undefined) {
      const local = (positionMs - loaded.offsetMs) / 1000;
      const produced = this.#remote?.duration ?? 0;
      // Beyond what a transcode has produced, a new session starting there beats waiting for the encoder.
      if (loaded.transcode && (local < 0 || local > produced + TRANSCODE_REACH)) {
        await this.load(loaded.work, { editionId: loaded.editionId, mediaFileId: loaded.mediaFileId, positionMs, quality: loaded.quality, leftOriginal: loaded.leftOriginal });
        return;
      }
      this.#auto.settle();
      this.#heardMs = positionMs;
      this.#awaitingPosition = false;
      this.#remote.currentTime = local;
      controller.seek();
    } else if ((action === "PAUSE") !== this.#remote.isPaused) {
      controller.playOrPause();
    }
    this.#publish();
  }

  // ---- music ----------------------------------------------------------------------------------
  //
  // A music queue goes to the device as a CAF queue (cast/AGENTS.md, Music): a
  // window of the server's queue from the current item, each track with its
  // own session and progress grant, and what the server adds later (a
  // station's refills, autoplay, the guest DJ) inserted as it plays on. Each
  // track carries the leveling and the equalizer chosen here and the server's
  // sweet-fade plan into it; one media element can't overlap two tracks, so the
  // receiver fades without overlapping.

  /** Whether a Cast session is open to send a queue to. */
  get connected(): boolean { return !!this.#session(); }

  /** Send the queue `snapshot` to the device in this session, from `positionMs` into its current item. */
  async castQueue(snapshot: { info: { id: string | null; title: string; repeat: string; shuffle: boolean }; items: QueueEntry[]; currentItemId: number | null }, positionMs: number): Promise<boolean> {
    const session = this.#session();
    const queueId = snapshot.info.id;
    if (!session || !queueId) return false;
    if (loopback()) {
      toast("Open NoFlex at this server’s network address, not localhost, to cast: a Cast device couldn’t reach this one.", "error");
      return false;
    }
    const { chrome } = sdk();
    await this.#finish(false);
    await this.#finishMusic(false);
    const music: MusicOnCast = { queueId, title: snapshot.info.title, loaded: [], tracks: new Map(), sessions: [], current: null, following: false, started: false };
    try {
      // Hidden tracks stay off the device, as moving on passes over them here; one picked in the queue is sent then (SKIP_TO).
      const window = deviceWindow(snapshot.items, snapshot.currentItemId, MUSIC_WINDOW);
      const items = (await Promise.all(window.map((entry) => this.#castItem(session, entry, snapshot.items, snapshot.info, music)))).filter(Boolean) as any[];
      if (!items.length) throw new Error("Nothing in this queue plays on Cast.");
      await this.#planFades(items, null, music);
      const first = items[0].media;
      const startsHere = first.customData.itemId === snapshot.currentItemId;
      const load = new chrome.cast.media.LoadRequest(first);
      load.autoplay = true;
      load.currentTime = startsHere ? positionMs / 1000 : 0;
      const repeat = snapshot.info.repeat === "ALL" ? chrome.cast.media.RepeatMode.ALL : snapshot.info.repeat === "ONE" ? chrome.cast.media.RepeatMode.SINGLE : chrome.cast.media.RepeatMode.OFF;
      load.queueData = new chrome.cast.media.QueueData(queueId, snapshot.info.title, "", repeat, items, 0, load.currentTime);
      first.customData = { ...first.customData, sender: { user: app.viewer?.id ?? null, queue: queueId } };
      music.loaded = items.map((item) => item.media.customData.itemId);
      music.current = music.loaded[0] ?? null;
      this.#music = music;
      await session.loadMedia(load);
      music.started = true;
      clearInterval(this.#musicBeat);
      this.#musicBeat = setInterval(() => void this.#musicTick(), MUSIC_BEAT_MS);
      this.#publish();
      return true;
    } catch (cause) {
      this.#music = music;
      await this.#finishMusic(false);
      toast(typeof cause === "string" ? `That Cast device couldn’t play this (${cause}).` : cause instanceof Error ? cause.message : "That Cast device couldn’t play this.", "error");
      return false;
    }
  }

  /** One queue entry as the device plays it: a session in a format it takes, and the leveling chosen here. */
  async #castItem(session: any, entry: QueueEntry, all: QueueEntry[], info: { shuffle: boolean }, music: MusicOnCast): Promise<any | null> {
    const { chrome } = sdk();
    const track = entry.track;
    try {
      const edition = (await request(new TrackEditionsStore(), { work: track.id }, { policy: CachePolicy.CacheOrNetwork })).editions[0];
      if (!edition) return null;
      const file = (await request(new TrackFilesStore(), { edition: edition.id })).mediaFiles[0];
      if (!file) return null;
      const settings = musicSettings.current;
      const started = (await request(new StartCastMusicSessionStore(), {
        media: file.id,
        capabilities: await this.#profile(session),
        audio: { quality: settings.qualityWifi, formats: CAST_AUDIO, maxSampleRate: 96000, maxBitDepth: 24, maxChannels: 2 },
      })).startPlaybackSession;
      const audio = started.audio;
      if (!audio) return null;
      music.sessions.push(started.sessionId);
      const at = all.findIndex((each) => each.itemId === entry.itemId);
      const album = track.parentId ?? null;
      const gain = level(settings.leveling, file.loudness, null, inAlbumOrder(album, [all[at - 1]?.track?.parentId, all[at + 1]?.track?.parentId], info.shuffle));
      const durationMs = audio.durationSamples && audio.sampleRate ? Math.round((audio.durationSamples * 1000) / audio.sampleRate) : track.runtimeMs ?? null;
      const url = absolute(audio.url);
      const media = new chrome.cast.media.MediaInfo(url, CAST_CONTENT[audio.container] ?? "audio/webm");
      media.streamType = chrome.cast.media.StreamType.BUFFERED;
      if (durationMs) media.duration = durationMs / 1000;
      const metadata = new chrome.cast.media.MusicTrackMediaMetadata();
      metadata.title = track.title;
      metadata.artist = track.musicTrack?.artistCredit ?? "";
      const albumName = albumTitle(track);
      if (albumName) metadata.albumName = albumName;
      if (track.indexNumber != null) metadata.trackNumber = track.indexNumber;
      const cover = coverOf(track);
      if (cover) metadata.images = [new chrome.cast.Image(absolute(cover))];
      media.metadata = metadata;
      media.customData = {
        protocol: PROTOCOL,
        music: true,
        workId: track.id,
        itemId: entry.itemId,
        durationMs,
        ...(started.progressToken != null ? { progress: { url: new URL(activeGraphqlUrl(), location.origin).href, token: started.progressToken } } : {}),
        ...(gain.by ? { gainDb: gain.gainDb, peakDb: gain.peakDb } : {}),
        eq: settings.equalizer,
        stream: { route: audio.route, codec: audio.codec, sampleRate: audio.sampleRate, bitDepth: audio.bitDepth, bitrateBps: audio.bitrateBps, lossless: audio.lossless },
      };
      const item = new chrome.cast.media.QueueItem(media);
      item.autoplay = true;
      // The receiver loads the next track this long before one ends.
      item.preloadTime = 20;
      music.tracks.set(entry.itemId, { work: track, durationMs, fileId: file.id });
      return item;
    } catch (cause) {
      console.warn("Cast: a track couldn’t be sent", cause);
      return null;
    }
  }

  /**
   * The server's sweet-fade plan into each of `items` from the one before it
   * (`after`, the item already on the device before the first), sent with the
   * incoming track: the receiver fades on it without overlapping the two.
   */
  async #planFades(items: any[], after: number | null, music: MusicOnCast): Promise<void> {
    const settings = musicSettings.current;
    if (!settings.sweetFades) return;
    const pairs = items.map((item, index) => [index ? items[index - 1].media.customData.itemId : after, item] as const);
    await Promise.all(pairs.map(async ([from, item]) => {
      const fromFile = from != null ? music.tracks.get(from)?.fileId : null;
      const toFile = music.tracks.get(item.media.customData.itemId)?.fileId;
      if (!fromFile || !toFile) return;
      const plan = await request(new MusicTransitionStore(), { from: fromFile, to: toFile, maxOverlap: settings.maxOverlapMs }, { policy: CachePolicy.CacheOrNetwork })
        .then((data) => data.musicTransition as TransitionPlan | null, () => null);
      if (plan?.mode === "SWEET") item.media.customData.transition = { after: from, ...plan };
    }));
  }

  /** The listener's equalizer changed: a device playing their music hears it at once. */
  setEqualizer(eq: Equalizer): void {
    if (!this.#music) return;
    this.#session()?.sendMessage(NAMESPACE, { type: "equalizer", eq }).catch(() => {});
  }

  /** The server's item the device is on, from what it's playing. */
  #musicItem(): number | null {
    const itemId = this.#remote?.mediaInfo?.customData?.itemId;
    return typeof itemId === "number" ? itemId : null;
  }

  #publishMusic(device: any): void {
    const music = this.#music!;
    const remote = this.#remote;
    const state = remote.playerState as string | null;
    const item = this.#musicItem();
    if (item != null && item !== music.current) {
      music.current = item;
      void this.#tellMusicPosition(0);
    }
    // The queue ran out, or someone else's media took the device: what it played is told to the server.
    if (music.started && !remote.isMediaLoaded) {
      void this.#finishMusic(true);
      return;
    }
    const playing = music.current != null ? music.tracks.get(music.current) : null;
    connect.external = [{
      online: true,
      device: { id: this.#id(device), name: device.friendlyName, client: [device.modelName, "Chromecast"].filter(Boolean).join(" · ") },
      playback: playing ? {
        state: state === "PLAYING" ? "PLAYING" : state === "PAUSED" ? "PAUSED" : "BUFFERING",
        positionMs: Math.max(0, Math.round((remote.currentTime ?? 0) * 1000)),
        durationMs: playing.durationMs,
        work: playing.work,
        queueId: music.queueId,
        queueItemId: music.current,
        volume: remote.volumeLevel ?? null,
      } : null,
      heardAt: Date.now(),
      via: "cast",
    } as unknown as RemoteDevice];
  }

  /** Tell the server's queue where the device is, and insert what the server has added since. */
  async #musicTick(): Promise<void> {
    const music = this.#music;
    if (!music) return;
    if (this.#remote?.playerState === "PLAYING") await this.#tellMusicPosition();
    if (music.following) return;
    music.following = true;
    try {
      const data: any = await request(new PlayQueueStore(), { id: music.queueId });
      const fresh: QueueEntry[] = [...(data.playQueue?.items ?? [])].sort((a: any, b: any) => a.index - b.index);
      if (this.#music !== music) return;
      const adding = toInsert(fresh, music.loaded);
      const ahead = music.loaded.length - Math.max(0, music.loaded.indexOf(music.current ?? music.loaded[0]!));
      const room = MUSIC_WINDOW - ahead + 1;
      if (!adding.length || room <= 0) return;
      const session = this.#session();
      const items = (await Promise.all(adding.slice(0, room).map((entry) => this.#castItem(session, entry, fresh, { shuffle: !!data.playQueue?.shuffle }, music)))).filter(Boolean);
      await this.#planFades(items, music.loaded.at(-1) ?? null, music);
      const media = session?.getMediaSession?.();
      if (!items.length || this.#music !== music || !media) return;
      music.loaded.push(...items.map((item: any) => item.media.customData.itemId));
      const { chrome } = sdk();
      media.queueInsertItems(new chrome.cast.media.QueueInsertItemsRequest(items), () => {}, (cause: unknown) => console.warn("Cast: the queue’s new tracks weren’t taken", cause));
    } catch (cause) {
      console.warn("Cast: following the queue", cause);
    } finally {
      music.following = false;
    }
  }

  /**
   * A track the device wasn't given, picked in the queue: a hidden one, which
   * the window leaves out. It goes in after the item playing and plays at once.
   */
  async #sendPicked(itemId: number): Promise<void> {
    const music = this.#music;
    const session = this.#session();
    if (!music || !session) return;
    try {
      const data: any = await request(new PlayQueueStore(), { id: music.queueId });
      const fresh: QueueEntry[] = [...(data.playQueue?.items ?? [])].sort((a: any, b: any) => a.index - b.index);
      const entry = fresh.find((each) => each.itemId === itemId);
      if (!entry?.track || this.#music !== music) return;
      const item = await this.#castItem(session, entry, fresh, { shuffle: !!data.playQueue?.shuffle }, music);
      const media = session.getMediaSession?.();
      if (!item || this.#music !== music || !media) return;
      const deviceItems: any[] = media.items ?? [];
      const at = deviceItems.findIndex((each: any) => each.itemId === media.currentItemId);
      const before = at >= 0 ? deviceItems[at + 1]?.itemId : undefined;
      const { chrome } = sdk();
      const insert = new chrome.cast.media.QueueInsertItemsRequest([item]);
      if (before != null) insert.insertBefore = before;
      const place = music.current != null ? music.loaded.indexOf(music.current) + 1 : music.loaded.length;
      music.loaded.splice(place, 0, itemId);
      media.queueInsertItems(insert, () => {
        const sent = (media.items ?? []).find((each: any) => each.media?.customData?.itemId === itemId);
        if (sent) media.queueJumpToItem(sent.itemId, () => {}, (cause: unknown) => console.warn("Cast: the device didn’t take that", cause));
      }, (cause: unknown) => console.warn("Cast: the picked track wasn’t taken", cause));
    } catch (cause) {
      console.warn("Cast: sending a picked track", cause);
    }
  }

  async #tellMusicPosition(at?: number): Promise<void> {
    const music = this.#music;
    if (!music || music.current == null) return;
    const position = at ?? Math.max(0, Math.round((this.#remote?.currentTime ?? 0) * 1000));
    await request(new PlayQueuePositionStore(), { id: music.queueId, item: music.current, position }).catch(() => {});
  }

  /** Stop following a queue on the device: its place told to the server when it ran out, its sessions closed. */
  async #finishMusic(tellServer: boolean): Promise<void> {
    const music = this.#music;
    if (!music) return;
    if (tellServer) await this.#tellMusicPosition();
    this.#music = null;
    clearInterval(this.#musicBeat);
    for (const id of music.sessions) void stopSession(id);
    this.#publish();
  }

  #controlMusic(action: Control, positionMs?: number, item?: number, volume?: number): void {
    const controller = this.#controller;
    const remote = this.#remote;
    const media = this.#session()?.getMediaSession?.();
    if (!controller || !remote) return;
    const failed = (cause: unknown) => console.warn("Cast: the device didn’t take that", cause);
    switch (action) {
      case "STOP": controller.stop(); void this.#finishMusic(true); return;
      case "PLAY": case "PAUSE": if ((action === "PAUSE") !== remote.isPaused) controller.playOrPause(); break;
      case "SEEK": if (positionMs !== undefined) { remote.currentTime = positionMs / 1000; controller.seek(); } break;
      case "NEXT": media?.queueNext(() => {}, failed); break;
      case "PREVIOUS": media?.queuePrev(() => {}, failed); break;
      case "SKIP_TO": {
        // The device numbers its items itself; ours rides along in each one's customData.
        const target = (media?.items ?? []).find((each: any) => each.media?.customData?.itemId === item);
        if (target) media.queueJumpToItem(target.itemId, () => {}, failed);
        else if (item != null) void this.#sendPicked(item);
        break;
      }
      case "SET_VOLUME": if (volume != null) { remote.volumeLevel = volume; controller.setVolumeLevel(); } break;
    }
    this.#publish();
  }
}

export const cast = new Cast();
