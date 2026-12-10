// SPDX-License-Identifier: AGPL-3.0-only
//
// Playback on Android: Media3's ExoPlayer in the host (hosts/android, NativePlayer.java)
// on a SurfaceView under the WebView, which turns transparent while it plays. The
// WebView's own <video> can't reach Dolby Vision or pass Dolby audio through. Every
// message from the host carries the player's state, so reads here are of the latest.

import type { AudioTrack, PlayerEvent, PlayerStats, VideoPlayer, VideoSource } from "$lib/player/types.js";
import { languageName } from "$format";

/** What the host sends `window.noflexPlayer`. */
interface HostMessage extends PlayerStats {
  id: number;
  type: "ready" | "playing" | "paused" | "waiting" | "time" | "ended" | "tracks" | "level" | "error" | "state";
  position: number;
  duration: number;
  buffered: number;
  paused: boolean;
  tracks?: { id: number; language: string; label: string }[];
  current?: number;
  levelHeight?: number;
  levelBitrate?: number;
  message?: string;
}

const native = (): any => (globalThis as any).NoFlexHost;
const players = new Map<number, ExoVideoPlayer>();
let nextId = 1;

function receive(message: HostMessage): void {
  players.get(message.id)?.receive(message);
}

/** The page's background, which would hide the surface behind it. See public/styles.css. */
function showVideo(shown: boolean): void {
  const value = shown ? "transparent" : "";
  document.documentElement.style.background = value;
  document.body.style.background = value;
}

export class ExoVideoPlayer implements VideoPlayer {
  private readonly id = nextId++;
  private listener: (event: PlayerEvent) => void = () => {};
  private disposed = false;
  private state: HostMessage = { id: this.id, type: "state", position: 0, duration: 0, buffered: 0, paused: true, width: 0, height: 0 };

  constructor() {
    (globalThis as any).noflexPlayer = receive;
    players.set(this.id, this);
    showVideo(true);
  }

  private emit(event: PlayerEvent): void { if (!this.disposed) this.listener(event); }
  on(listener: (event: PlayerEvent) => void): void { this.listener = listener; }

  receive(message: HostMessage): void {
    if (this.disposed) return;
    this.state = message;
    switch (message.type) {
      case "ready": case "playing": case "paused": case "waiting": case "time": case "ended":
        this.emit({ type: message.type });
        break;
      case "tracks": {
        const tracks: AudioTrack[] = (message.tracks ?? []).map((track) => ({ id: track.id, label: languageName(track.language) || track.label || `Track ${track.id + 1}` }));
        this.emit({ type: "tracks", tracks, current: message.current ?? 0 });
        break;
      }
      case "level":
        this.emit({ type: "level", height: message.levelHeight ?? 0, bitrateBps: message.levelBitrate ?? 0 });
        break;
      case "error":
        this.emit({ type: "error", message: message.message ?? "This stream couldn’t be played." });
        break;
      // "state" only refreshes what the reads below return.
    }
  }

  async load(source: VideoSource): Promise<void> {
    native().playerLoad(JSON.stringify({ ...source, id: this.id }));
  }

  play(): void { native().playerPlay(); }
  pause(): void { native().playerPause(); }
  seek(seconds: number): void {
    // Where it's going, until the host says where it is.
    this.state = { ...this.state, position: seconds };
    native().playerSeek(seconds);
    this.emit({ type: "seeking" });
  }
  position(): number { return this.state.position; }
  duration(): number { return this.state.duration; }
  seekableEnd(): number { return this.state.duration; }
  buffered(): number { return Math.max(this.state.buffered, this.state.position); }
  paused(): boolean { return this.state.paused; }
  setAudioTrack(id: number): void { native().playerSetAudioTrack(id); }
  setRate(rate: number): void { native().playerSetRate(rate); }
  setDialogueBoost(on: boolean): boolean { return native().playerSetDialogueBoost(on) === true; }
  stats(): PlayerStats {
    const { width, height, droppedFrames, totalFrames, bandwidthBps, streamBitrateBps, codec, decoder } = this.state;
    return { width, height, droppedFrames, totalFrames, bandwidthBps, streamBitrateBps, codec, decoder };
  }

  destroy(): void {
    if (this.disposed) return;
    this.disposed = true;
    players.delete(this.id);
    native().playerDestroy(this.id);
    if (!players.size) showVideo(false);
  }
}
