// SPDX-License-Identifier: AGPL-3.0-only
//
// Opening and closing sessions, ported from web/src/lib/playback.svelte.ts.

import { CHILD_PAGE, MEDIA_FILES, START_PLAYBACK, STOP_PLAYBACK, WORK_DETAIL } from "$lib/graphql/documents.js";
import { lookup, request } from "$lib/graphql.svelte.js";
import type { ResultOf } from "$lib/graphql/document.js";
import type { ClientCapabilities } from "$codecs";
import { decodeChoice, encodeChoice, sessionQuality, startingChoice, type QualityChoice } from "$quality";
import { host } from "$lib/host.js";
import { app, sessionOwner } from "$lib/session.svelte.js";
import { changeSetting, settings } from "$lib/settings.svelte.js";
import { playbackUrl } from "$lib/tokens.js";
import { isImageSubtitle, preferredAudio, preferredSubtitle } from "$tracks";
import type { Edition, PlaybackSession, SubtitleTrack, Work } from "$lib/types.js";
import { toast } from "$lib/ui.svelte.js";
import { userDataOf } from "$lib/watch.svelte.js";
import { listen, stop as stopListening } from "$lib/audiobook.svelte.js";
import { isMusic } from "$lib/music/types.js";

export interface Playback extends PlaybackSession {
  workId: string | null;
  title: string;
  subtitle?: string;
  work?: Work;
  /** Where to begin, in source time. */
  resumeMs?: number;
  edition?: Edition;
  mediaFileId?: string;
  audioStream?: number | null;
  audioStreams?: any[];
  subtitleTracks?: SubtitleTrack[];
  /** The subtitle track to start with, as text or burned in. */
  subtitleIndex?: number | null;
  burnedSubtitle?: number | null;
  quality?: QualityChoice;
  /** Auto moved this title off the original because it struggled. */
  leftOriginal?: boolean;
  /**
   * Dialogue boost was on when this session opened: the server filters its sound,
   * or the host's player shapes it (`Host.shapesDialogue`).
   */
  dialogueBoost?: boolean;
}

let generation = 0;
let currentOwner: (() => boolean) | null = null;
let preparing = $state.raw<{ id: string; isCurrent: () => boolean } | null>(null);

class PlayerState {
  current = $state.raw<Playback | null>(null);
  get preparing() { return preparing?.isCurrent() ? preparing.id : null; }
  /** Leaving, a black veil over the video and controls, then lifting off the page (`theater`). */
  veiled = $state(false);
}

export const player = new PlayerState();

function beginPlayback() {
  const owner = sessionOwner();
  if (!owner || app.phase !== "app") return null;
  const requested = ++generation;
  return { owner, isCurrent: () => generation === requested && app.phase === "app" && owner() };
}

type PlaybackRequest = NonNullable<ReturnType<typeof beginPlayback>>;

function acceptSession(session: PlaybackSession, opening: PlaybackRequest): boolean {
  if (opening.isCurrent()) return true;
  // On a profile switch the server times out the unused stream.
  void stopSession(session.sessionId, opening.owner);
  return false;
}

/** The last stream's bandwidth estimate, so the next one starts at a quality it can hold. */
export const measured: { bandwidthBps: number | null } = { bandwidthBps: null };

/** The quality this TV plays at: the viewer's pick here, else where their preferences start. */
export const qualityChoice = (): QualityChoice => decodeChoice(settings.quality, startingChoice(app.playbackPrefs.quality));
export const rememberQuality = (choice: QualityChoice) => changeSetting("quality", encodeChoice(choice));

/** What a session asks the server for; see `sessionQuality`. */
export type QualityRequest = ReturnType<typeof sessionQuality>;

export const isContainer = (work: Pick<Work, "kind"> | null | undefined) => ["SERIES", "SEASON", "ARTIST", "ALBUM"].indexOf(work?.kind ?? "") >= 0;
export const isPlayable = (work: Pick<Work, "kind"> | null | undefined) => !!work && !isContainer(work) && work.kind !== "PHOTO";
export const isAudioOnly = (work: Pick<Work, "kind"> | null | undefined) => ["TRACK", "AUDIO_BOOK"].indexOf(work?.kind ?? "") >= 0;

function absolute<Session extends PlaybackSession>(session: Session): Session {
  return { ...session, url: playbackUrl(session.url), subtitles: session.subtitles?.map((track) => ({ ...track, url: playbackUrl(track.url) })) };
}

/**
 * What this TV can play, less HDR when it's been turned off here. The viewer's
 * quality ceiling is the server's to hold.
 */
export async function playableHere(shapingDialogue = false): Promise<ClientCapabilities> {
  const capabilities = await host.capabilities(shapingDialogue);
  return settings.allowHdr ? capabilities : { ...capabilities, videoCodecs: capabilities.videoCodecs.map((codec) => ({ ...codec, videoRanges: [] })) };
}

/**
 * Open a session. A linear transcode (copied video) starts at `startPositionMs`, which
 * comes back as its offset; a video encode covers the whole title and comes back at 0.
 */
async function startSession(mediaFileId: string, subtitle: number | null, startPositionMs: number, audioStream: number | null, quality: QualityRequest, isCurrent: () => boolean): Promise<PlaybackSession & { dialogueBoost: boolean }> {
  // Dialogue boost is shaped here where the player can, and filtered by the server where it can't.
  const dialogueBoost = !!app.playbackPrefs.dialogueBoost;
  const allowed = await playableHere(dialogueBoost && host.shapesDialogue);
  const capabilities = quality.maxBitrateBps ? { ...allowed, maxBitrateBps: quality.maxBitrateBps } : allowed;
  const data = await request(START_PLAYBACK, {
    media: mediaFileId, capabilities, subtitle, start: Math.max(0, Math.round(startPositionMs)), audio: audioStream, adaptive: quality.adaptive,
    dialogueBoost: dialogueBoost && !host.shapesDialogue,
  }, { isCurrent });
  return { ...data.startPlaybackSession, dialogueBoost };
}

/** For deferred cleanup, pass the owner captured when playback opened. */
export function stopSession(sessionId: string | null | undefined, owner = sessionOwner()): Promise<void> {
  if (!sessionId || !owner?.()) return Promise.resolve();
  return request(STOP_PLAYBACK, { session: sessionId }, { isCurrent: owner }).then(() => {}, () => {});
}

export interface PlayOptions { editionId?: string; mediaFileId?: string; audioStream?: number | null; subtitleIndex?: number | null; fromStart?: boolean; positionMs?: number }

/**
 * Resolve a work down to a media file, open a session, hand it to the player.
 * Unless told otherwise that's the first edition, since a cut is the viewer's to
 * choose, and its first part's version that this TV plays best.
 */
export async function playWork(work: Work, options: PlayOptions = {}): Promise<boolean> {
  // A book plays its parts as one, in its own player.
  if (work.kind === "AUDIO_BOOK") return listen(work, { editionId: options.editionId, positionMs: options.positionMs, fromStart: options.fromStart });
  // Tracks, albums and artists play through the music player's queue, never this one.
  if (isMusic(work)) return import("$lib/music/engine.svelte.js").then((engine) => engine.playWork(work));
  if (player.preparing) return false;
  stopListening();
  const opening = beginPlayback();
  if (!opening) return false;
  const { isCurrent } = opening;
  const pending = { id: work.id, isCurrent };
  preparing = pending;
  try {
    const detail = await lookup(WORK_DETAIL, { id: work.id }, { isCurrent });
    if (!isCurrent()) return false;
    const editions = detail.editions ?? [];
    const edition = editions.find((item) => item.id === options.editionId) ?? editions[0];
    if (!edition) throw new Error(`“${work.title}” has nothing playable attached yet.`);
    const bestFor = options.mediaFileId ? null : await playableHere();
    const media = await lookup(MEDIA_FILES, { edition: edition.id, bestFor }, { isCurrent });
    if (!isCurrent()) return false;
    const file = media.mediaFiles.find((item) => item.id === options.mediaFileId) ?? media.mediaFiles[0];
    if (!file) throw new Error("This edition has no media files on disk.");
    const audioStream = options.audioStream !== undefined ? options.audioStream : preferredAudio(file.probe?.audio, app.playbackPrefs);
    const subtitleIndex = options.subtitleIndex !== undefined ? options.subtitleIndex : preferredSubtitle(file.subtitleTracks, app.playbackPrefs);
    const burnedSubtitle = subtitleIndex != null && isImageSubtitle(file.subtitleTracks?.[subtitleIndex]) ? subtitleIndex : null;
    const known = userDataOf(detail.work ?? work);
    const resume = options.positionMs ?? (options.fromStart || known?.played ? 0 : known?.positionMs ?? 0);
    const quality = qualityChoice();
    const session = await startSession(file.id, burnedSubtitle, resume, audioStream, sessionQuality(quality, null), isCurrent);
    if (!acceptSession(session, opening)) return false;
    currentOwner = opening.owner;
    player.current = {
      ...absolute(session),
      workId: work.id,
      title: detail.work?.title ?? work.title,
      subtitle: subtitleFor(detail.work ?? work),
      work: detail.work ?? work,
      resumeMs: resume,
      edition,
      mediaFileId: file.id,
      audioStream,
      audioStreams: file.probe?.audio ?? [],
      subtitleTracks: file.subtitleTracks ?? [],
      subtitleIndex,
      burnedSubtitle,
      quality,
    };
    return true;
  } catch (cause) {
    if (isCurrent()) toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  } finally {
    if (preparing === pending) preparing = null;
  }
}

export interface SessionChange { audioStream?: number | null; quality?: QualityChoice; leftOriginal?: boolean }

/**
 * Replace the current session with one starting at `positionMs`: to burn in a subtitle,
 * change the audio of a transcode, seek a linear one far from its offset, play at
 * another quality, or follow dialogue boost where the player can't switch it as it plays.
 */
export async function restartSession(subtitle: number | null, positionMs: number, change: SessionChange = {}): Promise<boolean> {
  const current = player.current;
  if (!current?.mediaFileId || !currentOwner?.() || player.preparing) return false;
  const opening = beginPlayback();
  if (!opening) return false;
  const { isCurrent } = opening;
  const quality = change.quality ?? current.quality ?? qualityChoice();
  // A new choice starts over on the original, if that's where it starts.
  const leftOriginal = change.leftOriginal ?? (change.quality ? false : current.leftOriginal ?? false);
  try {
    await stopSession(current.sessionId, isCurrent);
    if (!isCurrent()) return false;
    const audio = change.audioStream !== undefined ? change.audioStream : current.audioStream ?? null;
    const session = await startSession(current.mediaFileId, subtitle, positionMs, audio, sessionQuality(quality, current.decision?.source ?? null, leftOriginal), isCurrent);
    if (!acceptSession(session, opening)) return false;
    // The ladder a session offers depends on the limit it was asked with; the first one's is the whole of it.
    const qualities = current.qualities?.length ? current.qualities : session.qualities;
    player.current = { ...current, ...absolute(session), qualities, resumeMs: positionMs, audioStream: audio, burnedSubtitle: subtitle, quality, leftOriginal };
    return true;
  } catch (cause) {
    if (isCurrent()) toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  }
}

export function closePlayer(): void {
  generation += 1;
  preparing = null;
  currentOwner = null;
  player.current = null;
}

export function subtitleFor(work: Work | null | undefined): string {
  if (!work) return "";
  if (work.kind === "EPISODE" && work.indexNumber != null) {
    const episode = work.indexEnd != null ? `E${work.indexNumber}–${work.indexEnd}` : `E${work.indexNumber}`;
    return work.parentIndex != null ? `S${work.parentIndex} · ${episode}` : episode;
  }
  return work.year ? String(work.year) : "";
}

export const byIndex = (a: Work, b: Work) => (a.parentIndex ?? 0) - (b.parentIndex ?? 0) || (a.indexNumber ?? 1e9) - (b.indexNumber ?? 1e9) || String(a.title).localeCompare(String(b.title));

/**
 * Every direct child of `parentId`, in index order. Pages through because the complexity budget caps a page at 60 cards.
 * `read` is `lookup` where playing wants the cache's copy, else the table's policy.
 */
export async function fetchChildren(libraryId: string, parentId: string, read: typeof lookup = request): Promise<Work[]> {
  const items: Work[] = [];
  const seen = new Set<string>();
  let cursor: string | null = null;
  do {
    const data: ResultOf<typeof CHILD_PAGE> = await read(CHILD_PAGE, { library: libraryId, parent: parentId, after: cursor });
    for (const item of data.works.nodes) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      items.push(item);
    }
    cursor = data.works.pageInfo?.hasNextPage ? data.works.pageInfo.endCursor ?? null : null;
  } while (cursor);
  return items.sort(byIndex);
}

/** The episode or track after `work` within its parent, if any. */
export async function nextSibling(work: Work): Promise<Work | null> {
  if (!work.parentId || ["EPISODE", "TRACK"].indexOf(work.kind) < 0) return null;
  try {
    const siblings = await fetchChildren(work.libraryId, work.parentId, lookup);
    const index = siblings.findIndex((item) => item.id === work.id);
    return index >= 0 ? siblings[index + 1] ?? null : null;
  } catch {
    return null;
  }
}
