// SPDX-License-Identifier: AGPL-3.0-only

// A photo's video plays through the sessions a title plays through: the
// server decides from what this browser decodes whether it gets the file as
// it is or a stream transcoded live for it, and hls.js plays a stream as the
// player does. A public link's viewer starts one with the link's token.

import { StartPhotoPlaybackStore, StartSharedPhotoPlaybackStore, StopSharedPhotoPlaybackStore } from "$houdini";
import { clientCapabilities } from "$codecs";
import { request } from "$lib/graphql.js";
import { hlsOptions } from "$lib/hls.js";
import { stopSession, type Session } from "$lib/playback.svelte.js";
import { mediaUrl } from "$lib/tokens.js";

export interface PhotoStream extends Session {
  /** The public link's token it was started with. */
  share?: string;
}

/** Open a session for `workId`'s video, or its `motion` clip; through `share`'s link when given. */
export async function startPhotoStream(workId: string, options: { motion?: boolean; share?: string } = {}): Promise<PhotoStream> {
  const capabilities = await clientCapabilities();
  const session = options.share
    ? (await request(new StartSharedPhotoPlaybackStore(), { token: options.share, work: workId, capabilities })).startSharedPhotoPlayback
    : (await request(new StartPhotoPlaybackStore(), { work: workId, motion: options.motion ?? false, capabilities })).startPhotoPlayback;
  return { ...(session as Session), url: mediaUrl(session.url), share: options.share };
}

/** End a session; best effort, a dead one is already gone. */
export function stopPhotoStream(stream: PhotoStream | null | undefined): void {
  if (!stream) return;
  if (stream.share) request(new StopSharedPhotoPlaybackStore(), { token: stream.share, session: stream.sessionId }).catch(() => {});
  else stopSession(stream.sessionId);
}

/** Network failures in a row past which a stream is given up on: its session has ended. */
const GIVE_UP = 3;

/**
 * Play `stream` in `video` from `startSeconds`: the file itself, or its
 * playlist through hls.js. `failed` hears why it can't play. Returns what
 * lets go of it.
 */
export function attachStream(video: HTMLVideoElement, stream: Session, failed: (why: string) => void, startSeconds = 0): () => void {
  if (stream.route === "DIRECT") {
    video.src = startSeconds > 0 ? `${stream.url}#t=${startSeconds}` : stream.url;
    return () => { video.removeAttribute("src"); video.load(); };
  }
  let disposed = false;
  let hls: any = null;
  import("hls.js").then(({ default: Hls }) => {
    if (disposed) return;
    if (!Hls.isSupported()) {
      if (video.canPlayType("application/vnd.apple.mpegurl")) video.src = stream.url;
      else failed("This browser can't play streams.");
      return;
    }
    hls = new Hls(hlsOptions(startSeconds));
    hls.loadSource(stream.url);
    hls.attachMedia(video);
    let lost = 0;
    hls.on(Hls.Events.FRAG_LOADED, () => { lost = 0; });
    hls.on(Hls.Events.ERROR, (_event: unknown, data: any) => {
      if (!data.fatal) return;
      if (data.type === Hls.ErrorTypes.NETWORK_ERROR && ++lost < GIVE_UP) hls.startLoad();
      else if (data.type === Hls.ErrorTypes.MEDIA_ERROR) hls.recoverMediaError();
      else { failed("This video stopped playing."); hls.destroy(); hls = null; }
    });
  }).catch(() => { if (!disposed) failed("Streaming isn't available."); });
  return () => { disposed = true; hls?.destroy(); hls = null; };
}
