// SPDX-License-Identifier: AGPL-3.0-only
//
// Everything that differs between what runs this app. `src/` is written once; a
// host answers these. The Vite targets are told apart by `__TARGET__`, which folds
// away the others' code.

import { browserDeviceName } from "$devices";
import type { ClientCapabilities } from "$codecs";
import type { VideoPlayer } from "$lib/player/types.js";
import { exitTizen } from "./tizen.js";

export interface HostStorage {
  get(key: string): string | null;
  set(key: string, value: string): void;
  remove(key: string): void;
}

/** What a phone on the network sends to set this TV up: its server, and a code it has already approved. */
export interface SetUpRequest {
  server: string;
  code: string;
  /** The phone's name, for saying who did it. */
  from?: string;
}

/** What dictation hears: the voice's level (0–1), the words so far, and that it stopped. */
export type DictationEvent =
  | { type: "ready" }
  | { type: "level"; level: number }
  | { type: "text"; text: string; final: boolean }
  | { type: "end"; error: string | null };

/** One phrase at a time, from the platform's speech recognizer. See `$lib/speech.svelte.ts`. */
export interface HostDictation {
  /** Whether words and level arrive as they're heard, rather than one phrase at the end. */
  live: boolean;
  start(prompt: string, listener: (event: DictationEvent) => void): void;
  /** Stop listening; what was heard so far still arrives as final. */
  stop(): void;
  /** Stop and drop it. */
  cancel(): void;
  /** While true, the remote's search or microphone key reaches the page as `BrowserSearch`. */
  takeVoiceKeys?(take: boolean): void;
}

/** Null once the TV is signed in, or a sentence for the phone saying why not. */
export type SetUpHandler = (request: SetUpRequest) => Promise<string | null>;

export interface Host {
  /** Shown in the viewer's device list, with `deviceName`. */
  clientName: string;
  deviceName(): string;
  storage: HostStorage;
  /** What this TV plays; `shapingDialogue`, while its player shapes the sound for dialogue boost. */
  capabilities(shapingDialogue?: boolean): Promise<ClientCapabilities>;
  createPlayer(): Promise<VideoPlayer>;
  /** The player shapes the sound for dialogue boost itself; elsewhere the server filters the stream. */
  shapesDialogue: boolean;
  /** Leave the app. Hosts where the system does that on an unhandled Back have none. */
  exit?(): void;
  /** Hold off the screensaver during playback, where the system won't do it for a <video> or layer. */
  keepAwake?(on: boolean): void;
  /**
   * Be findable on the network by the viewer's phone, which then sets this TV up, while
   * there's a handler; null stops. Hosts that can't take a connection have none.
   */
  awaitSetUp?(handler: SetUpHandler | null): void;
  /** Dictation into text fields. Hosts that can't recognise speech have none. */
  dictation?: HostDictation;
  /** Whether the system's clock reads 12-hour (true) or 24-hour (false); undefined leaves it to the locale. */
  hour12?(): boolean | undefined;
}

// Private windows and blocked site data throw on access.
const webStorage: HostStorage = {
  get: (key) => { try { return localStorage.getItem(key); } catch { return null; } },
  set: (key, value) => { try { localStorage.setItem(key, value); } catch { /* unavailable */ } },
  remove: (key) => { try { localStorage.removeItem(key); } catch { /* unavailable */ } },
};

const declaredGlobal = (name: string): any => (globalThis as any)[name];

// Android plays through the host's ExoPlayer, an APK from before it through the WebView.
const exoPlayer = __TARGET__ === "android" && !!declaredGlobal("NoFlexHost")?.playerLoad;

function targetDeviceName(): string {
  if (__TARGET__ === "browser") return browserDeviceName(navigator);
  // An APK from before the host could say.
  if (__TARGET__ === "android") return declaredGlobal("NoFlexHost")?.deviceName?.() ?? "Android TV";
  return __TARGET__ === "tizen" ? "Samsung TV" : "LG TV";
}

function exitTarget(): (() => void) | undefined {
  if (__TARGET__ === "tizen") return exitTizen;
  // disableBackHistoryAPI leaves leaving to us; webOS's own launcher takes it from here.
  if (__TARGET__ === "webos") return () => window.close();
  if (__TARGET__ === "android") return () => declaredGlobal("NoFlexHost")?.exit();
  return undefined;
}

// The Android host serves a request on its own thread and blocks it on the answer, which
// the page gives through `setUpReply`. See hosts/android/AGENTS.md.
function awaitSetUpAndroid(handler: SetUpHandler | null): void {
  const native = declaredGlobal("NoFlexHost");
  (globalThis as any).noflexSetUp = handler && ((id: number, body: string) => {
    const reply = (error: string | null) => native.setUpReply(id, JSON.stringify(error ? { error } : { ok: true }));
    let request: SetUpRequest;
    try {
      request = JSON.parse(body);
      if (typeof request?.server !== "string" || typeof request.code !== "string") throw new Error();
    } catch {
      reply("The TV didn’t understand that request.");
      return;
    }
    handler(request).then(reply, (cause) => reply(cause instanceof Error ? cause.message : String(cause)));
  });
  native.awaitSetUp(handler ? host.clientName : null);
}

// The host's recognizer (Dictation.java), or the system's voice screen over the app,
// answers through `noflexDictation`. See hosts/android/AGENTS.md.
function androidDictation(): HostDictation | undefined {
  const native = declaredGlobal("NoFlexHost");
  if (typeof native?.canDictate !== "function" || !native.canDictate()) return undefined;
  return {
    live: !!native.dictatesLive?.(),
    start(prompt, listener) {
      (globalThis as any).noflexDictation = listener;
      native.dictate(prompt);
    },
    stop: () => native.dictateStop(),
    cancel: () => native.dictateCancel(),
    takeVoiceKeys: (take) => native.takeVoiceKeys(take),
  };
}

export const host: Host = {
  clientName: "NoFlex TV",
  deviceName: targetDeviceName,
  storage: webStorage,
  capabilities: exoPlayer
    ? (shapingDialogue) => import("$lib/player/android.js").then(({ nativeCapabilities }) => nativeCapabilities(shapingDialogue))
    : () => import("$lib/player/capabilities.js").then(({ clientCapabilities }) => clientCapabilities()),
  createPlayer: exoPlayer
    ? () => import("$lib/player/exoplayer.js").then(({ ExoVideoPlayer }) => new ExoVideoPlayer())
    : () => import("$lib/player/html.js").then(({ HtmlVideoPlayer }) => new HtmlVideoPlayer()),
  // A TV browser's hardware video pipeline bypasses Web Audio, so only ExoPlayer can.
  // An APK from before it could has the server do it.
  shapesDialogue: exoPlayer && !!declaredGlobal("NoFlexHost")?.playerSetDialogueBoost,
  exit: exitTarget(),
  keepAwake: __TARGET__ === "android" ? (on) => declaredGlobal("NoFlexHost")?.keepAwake(on) : undefined,
  awaitSetUp: __TARGET__ === "android" ? awaitSetUpAndroid : undefined,
  dictation: __TARGET__ === "android" ? androidDictation() : undefined,
  // An APK from before the host could say leaves it to the locale.
  hour12: __TARGET__ === "android" ? () => {
    const native = declaredGlobal("NoFlexHost");
    return typeof native?.uses24HourClock === "function" ? !native.uses24HourClock() : undefined;
  } : undefined,
};

export function configureHost(overrides: Partial<Host>): void { Object.assign(host, overrides); }
