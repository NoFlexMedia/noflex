// SPDX-License-Identifier: AGPL-3.0-only
//
// NoFlex Connect from the receiving side: this TV listens for commands from the
// viewer's other devices and tells the server what it's playing, which is also how
// it stays listed as there. The player hands over its transport while it's open, so
// a command steers it as the remote does. Music takes a whole play queue
// (`LOAD_QUEUE`), is stepped through it (`NEXT`, `PREVIOUS`, `SKIP_TO`) and set
// louder or softer (`SET_VOLUME`), and says which queue, item and volume it's at.

import { DEVICE_COMMANDS, REPORT_DEVICE_STATE } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { canSubscribe, subscribe } from "$lib/live.js";
import { closePlayer, playWork } from "$lib/playback.svelte.js";
import { deviceState as musicState, loadQueue, music, next, pause as pauseMusic, playItem, previous, resume as resumeMusic, seek as seekMusic, setVolume, stopMusic } from "$lib/music/engine.svelte.js";
import { thisDeviceId } from "$lib/session.svelte.js";
import type { Work } from "$lib/types.js";

// Well inside the server's 40 s of silence before a device counts as gone.
const REPORT_MS = 5000;

type PlayState = "PLAYING" | "PAUSED" | "BUFFERING";

export interface DeviceState { workId: string; state: PlayState; positionMs: number; durationMs: number | null; queueId?: string | null; queueItemId?: number | null; volume?: number | null }

/** What the open player lets a command do. */
export interface Transport {
  play(): void;
  pause(): void;
  seekTo(seconds: number): void;
  /** Close the player, as Back does. */
  stop(): void;
  /** End the current session so another title can replace it, as moving to the next episode does. */
  finish(): Promise<void>;
  state(): DeviceState | null;
}

interface Command {
  kind: "LOAD" | "LOAD_QUEUE" | "PLAY" | "PAUSE" | "SEEK" | "STOP" | "NEXT" | "PREVIOUS" | "SKIP_TO" | "SET_VOLUME";
  workId: string | null;
  editionId: string | null;
  mediaFileId: string | null;
  positionMs: number | null;
  queueId: string | null;
  queueItemId: number | null;
  volume: number | null;
}

let transport: Transport | null = null;

// A title this TV has been asked to start and hasn't got playing yet. Said as loading, or the idle
// reports between the command and the player would take back what the controllers were shown.
let loading: DeviceState | null = null;
const LOADING_MS = 30_000;

export function setTransport(next: Transport | null): void {
  transport = next;
  if (next) reportNow();
}

/** What to say now: the title being started until the player has taken it over, else what's playing. */
function current(): DeviceState | null {
  const playing = transport?.state() ?? musicState();
  if (loading && playing?.workId === loading.workId) loading = null;
  return loading ?? playing;
}

/** Drop `mine` if it is still the transport, and say so at once: the controllers' bar shouldn't wait for the next report to go. */
export function clearTransport(mine: Transport): void {
  if (transport !== mine) return;
  transport = null;
  reportNow();
}

/** Say what this TV is doing now, for the moments it changes. Best effort: the next report says it again. */
export function reportNow(): void {
  if (!listening) return;
  const playback = current();
  request(REPORT_DEVICE_STATE, { device: thisDeviceId(), playback }).catch(() => {});
}

async function load(command: Command): Promise<void> {
  if (!command.workId) return;
  loading = { workId: command.workId, state: "BUFFERING", positionMs: command.positionMs ?? 0, durationMs: null };
  const mine = loading;
  setTimeout(() => { if (loading === mine) loading = null; }, LOADING_MS);
  reportNow();
  await transport?.finish();
  // The title is resolved by its id alone; the player takes everything else from the server.
  const played = await playWork({ id: command.workId, title: "" } as Work, {
    editionId: command.editionId ?? undefined,
    mediaFileId: command.mediaFileId ?? undefined,
    positionMs: command.positionMs ?? undefined,
  });
  // Played, the player says so itself once it mounts; failed, nothing will.
  if (!played && loading === mine) {
    loading = null;
    reportNow();
  }
}

/** Play a queue another device handed this TV, from the item and place it says. */
async function loadMusic(command: Command): Promise<void> {
  if (!command.queueId) return;
  await transport?.finish();
  closePlayer();
  await loadQueue(command.queueId, command.positionMs, command.queueItemId);
  reportNow();
}

function handle(command: Command): void {
  // Music takes the commands while it's what plays here; the video player otherwise.
  const listening = !transport && !!music.current;
  switch (command.kind) {
    case "LOAD": void load(command); break;
    case "LOAD_QUEUE": void loadMusic(command); break;
    case "PLAY": if (listening) resumeMusic(); else transport?.play(); break;
    case "PAUSE": if (listening) pauseMusic(); else transport?.pause(); break;
    case "SEEK":
      if (command.positionMs == null) break;
      if (listening) seekMusic(command.positionMs); else transport?.seekTo(command.positionMs / 1000);
      break;
    case "STOP": if (listening) stopMusic(); else transport?.stop(); break;
    case "NEXT": if (listening) next(); break;
    case "PREVIOUS": if (listening) previous(); break;
    case "SKIP_TO": if (listening && command.queueItemId != null) playItem(command.queueItemId); break;
    case "SET_VOLUME": if (command.volume != null && listening) setVolume(command.volume); break;
  }
  if (listening) setTimeout(reportNow, 300);
}

let listening = false;

/** Listen for the viewer's other devices for as long as the returned function isn't called. */
export function startRemote(): () => void {
  if (!canSubscribe()) return () => {};
  listening = true;
  const stop = subscribe(DEVICE_COMMANDS, { device: thisDeviceId() }, (data) => handle(data.deviceCommands));
  reportNow();
  const timer = setInterval(reportNow, REPORT_MS);
  return () => {
    listening = false;
    stop();
    clearInterval(timer);
  };
}
