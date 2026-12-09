// SPDX-License-Identifier: AGPL-3.0-only
//
// Where a queued track's sound comes from: its file, loudness and tags, a
// session that delivers it as this browser asked, and its bytes fetched
// ahead. All of it goes through `source`, one object an offline copy can
// replace wholesale (`useTrackSource`) to play from what's on the device.

import { CachePolicy, StartMusicSessionStore, TrackEditionsStore, TrackFilesStore, TrackTagsStore } from "$houdini";
import { clientCapabilities } from "$codecs";
import { request } from "$lib/graphql.js";
import { stopSession } from "$lib/playback.svelte.js";
import { mediaUrl } from "$lib/tokens.js";
import type { AudioFormatSupport, AudioQuality, Delivered } from "$lib/music/delivery.js";
import type { Measured, Tagged } from "$lib/music/leveling.js";
import type { Samples } from "$lib/music/gapless.js";

/** A track's file and what leveling reads of it. */
export interface TrackFile {
  workId: string;
  mediaFileId: string;
  loudness: (Measured & { durationMs?: number | null }) | null;
  tags: Tagged | null;
  /** Its length as the library knows it, ms, for a delivery that doesn't say. */
  runtimeMs: number | null;
}

/** A track ready to play: what's delivered, where from, and the session holding it. */
export interface Stream {
  sessionId: string | null;
  url: string;
  delivery: Delivered & Samples;
}

export interface TrackSource {
  /** The file a track plays from, with its loudness and tags. */
  resolve(work: { id: string; runtimeMs?: number | null }): Promise<TrackFile>;
  /** A delivery of `file` in one of `formats` at `quality`. */
  open(file: TrackFile, options: { quality: AudioQuality; formats: AudioFormatSupport[] }): Promise<Stream>;
  /** The delivery's bytes, as a stream. */
  bytes(stream: Stream, signal: AbortSignal): Promise<ReadableStream<Uint8Array>>;
  /** Let a delivery go. */
  close(stream: Stream): void;
}

const server: TrackSource = {
  async resolve(work) {
    const { editions } = await request(new TrackEditionsStore(), { work: work.id }, { policy: CachePolicy.CacheOrNetwork });
    const edition = editions?.[0];
    if (!edition) throw new Error("This track has no recording attached.");
    const [{ mediaFiles }, tags] = await Promise.all([
      request(new TrackFilesStore(), { edition: edition.id }),
      request(new TrackTagsStore(), { work: work.id }, { policy: CachePolicy.CacheOrNetwork }).catch(() => null),
    ]);
    const file = mediaFiles?.[0];
    if (!file) throw new Error("This track’s file isn’t on disk.");
    return {
      workId: work.id,
      mediaFileId: file.id,
      loudness: file.loudness ?? null,
      tags: tags?.work?.musicTrack?.replayGain ?? null,
      runtimeMs: file.loudness?.durationMs ?? edition.runtimeMs ?? work.runtimeMs ?? null,
    };
  },

  async open(file, options) {
    const data = await request(new StartMusicSessionStore(), { media: file.mediaFileId, capabilities: await clientCapabilities(), audio: options });
    const session = data.startPlaybackSession;
    const audio = session.audio;
    if (!audio) throw new Error("The server didn’t offer this track as audio.");
    return { sessionId: session.sessionId, url: mediaUrl(audio.url) as string, delivery: audio };
  },

  async bytes(stream, signal) {
    const cached = prefetched.get(stream.url);
    if (cached) return (await cached).stream();
    const response = await fetch(stream.url, { signal });
    if (!response.ok || !response.body) throw new Error(`The track couldn’t be fetched (${response.status}).`);
    return response.body;
  },

  close(stream) {
    prefetched.delete(stream.url);
    void stopSession(stream.sessionId);
  },
};

let current: TrackSource = server;

/** What tracks are played from: the server, unless an offline copy has taken over. */
export const source = (): TrackSource => current;

/** Play tracks from `custom` instead of the server; null goes back to the server. */
export function useTrackSource(custom: TrackSource | null): void {
  current = custom ?? server;
}

// ---- fetching ahead --------------------------------------------------------------------

/** A track up next is fetched whole while the one before plays; beyond this it streams when its turn comes. */
const PREFETCH_MAX_BYTES = 96 * 1024 * 1024;
const prefetched = new Map<string, Promise<Blob>>();

/**
 * Fetch a delivery's bytes now, so its turn starts from memory. Only for the
 * server's own deliveries; a file larger than is worth holding is left to
 * stream, its encode already started by the session.
 */
export function prefetch(stream: Stream): void {
  if (current !== server || prefetched.has(stream.url)) return;
  const fetched = fetch(stream.url).then(async (response) => {
    const length = Number(response.headers.get("content-length") ?? 0);
    if (!response.ok || length > PREFETCH_MAX_BYTES) {
      void response.body?.cancel();
      throw new Error("not prefetched");
    }
    return response.blob();
  });
  prefetched.set(stream.url, fetched);
  fetched.catch(() => prefetched.delete(stream.url));
}

/** A URL an element can play the delivery from: the bytes held, else the server's. */
export async function playableUrl(stream: Stream): Promise<{ url: string; release: () => void }> {
  const held = prefetched.get(stream.url);
  const blob = held ? await held.catch(() => null) : null;
  if (!blob) return { url: stream.url, release: () => {} };
  const url = URL.createObjectURL(blob);
  return { url, release: () => URL.revokeObjectURL(url) };
}
