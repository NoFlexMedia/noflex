// SPDX-License-Identifier: AGPL-3.0-only
//
// Everything that differs between what runs this app. `src/` is written once; a
// host answers these. The Vite targets are told apart by `__TARGET__`, which folds
// away the others' code; NativeScript has no DOM, so its boot file calls
// `configureHost` before importing the app.

import { browserDeviceName } from "$devices";
import type { ClientCapabilities } from "$codecs";
import type { VideoPlayer } from "$lib/player/types.js";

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

/** Null once the TV is signed in, or a sentence for the phone saying why not. */
export type SetUpHandler = (request: SetUpRequest) => Promise<string | null>;

export interface Host {
  /** Shown in the viewer's device list, with `deviceName`. */
  clientName: string;
  deviceName(): string;
  storage: HostStorage;
  capabilities(): Promise<ClientCapabilities>;
  createPlayer(): Promise<VideoPlayer>;
  /** Leave the app. Hosts where the system does that on an unhandled Back have none. */
  exit?(): void;
  /** Called once the first page has drawn. */
  ready?(): void;
  /** Hold off the screensaver during playback, where the system won't do it for a <video> or layer. */
  keepAwake?(on: boolean): void;
  /**
   * Be findable on the network by the viewer's phone, which then sets this TV up, while
   * there's a handler; null stops. Hosts that can't take a connection have none.
   */
  awaitSetUp?(handler: SetUpHandler | null): void;
  /**
   * Hear what the viewer says, through the system's own voice input: the words, or null
   * when they said nothing or backed out. Hosts that can't listen have none.
   */
  listen?(prompt: string): Promise<string | null>;
}

// Private windows and blocked site data throw on access.
const webStorage: HostStorage = {
  get: (key) => { try { return localStorage.getItem(key); } catch { return null; } },
  set: (key, value) => { try { localStorage.setItem(key, value); } catch { /* unavailable */ } },
  remove: (key) => { try { localStorage.removeItem(key); } catch { /* unavailable */ } },
};

const TARGET_NAMES: Record<string, string> = { tizen: "Samsung TV", webos: "LG TV", android: "Android TV", firebolt: "RDK TV" };

const declaredGlobal = (name: string): any => (globalThis as any)[name];

// Android plays through the host's ExoPlayer, an APK from before it through the WebView.
const exoPlayer = __TARGET__ === "android" && !!declaredGlobal("NoFlexHost")?.playerLoad;

function targetDeviceName(): string {
  if (__TARGET__ === "browser") return browserDeviceName(navigator);
  // An APK from before the host could say.
  if (__TARGET__ === "android") return declaredGlobal("NoFlexHost")?.deviceName?.() ?? TARGET_NAMES.android!;
  return TARGET_NAMES[__TARGET__] ?? "TV";
}

function exitTarget(): (() => void) | undefined {
  if (__TARGET__ === "tizen") return () => declaredGlobal("tizen")?.application.getCurrentApplication().exit();
  // disableBackHistoryAPI leaves leaving to us; webOS's own launcher takes it from here.
  if (__TARGET__ === "webos") return () => window.close();
  if (__TARGET__ === "android") return () => declaredGlobal("NoFlexHost")?.exit();
  if (__TARGET__ === "firebolt") return () => { void import("@firebolt-js/sdk").then(({ Lifecycle }) => Lifecycle.close("userExit" as any)); };
  return undefined;
}

function readyTarget(): void {
  // Without this the remote's media keys never reach the page.
  if (__TARGET__ === "tizen") {
    try { declaredGlobal("tizen")?.tvinputdevice.registerKeyBatch(["MediaPlay", "MediaPause", "MediaPlayPause", "MediaStop", "MediaFastForward", "MediaRewind"]); } catch { /* an older model; the arrows still seek */ }
    // Apart from the batch, so a model refusing it can't cost the media keys.
    try { declaredGlobal("tizen")?.tvinputdevice.registerKey("Info"); } catch { /* holding OK still opens a card's menu */ }
  }
  // A Firebolt platform keeps an app on its splash until told it can draw.
  if (__TARGET__ === "firebolt") void import("@firebolt-js/sdk").then(({ Lifecycle }) => Lifecycle.ready());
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

// One listen at a time: the system's voice input covers the app until it answers,
// through `noflexHeard`. See hosts/android/AGENTS.md.
let heard: ((text: string | null) => void) | undefined;
function hear(text: string | null): void {
  const waiting = heard;
  heard = undefined;
  waiting?.(text?.trim() || null);
}
function listenAndroid(prompt: string): Promise<string | null> {
  hear(null);
  (globalThis as any).noflexHeard = hear;
  return new Promise((resolve) => {
    heard = resolve;
    declaredGlobal("NoFlexHost").listen(prompt);
  });
}

export const host: Host = {
  clientName: "NoFlex TV",
  deviceName: targetDeviceName,
  storage: webStorage,
  capabilities: exoPlayer
    ? () => import("$lib/player/android.js").then(({ nativeCapabilities }) => nativeCapabilities())
    : () => import("$lib/player/capabilities.js").then(({ clientCapabilities }) => clientCapabilities()),
  createPlayer: exoPlayer
    ? () => import("$lib/player/exoplayer.js").then(({ ExoVideoPlayer }) => new ExoVideoPlayer())
    : () => import("$lib/player/html.js").then(({ HtmlVideoPlayer }) => new HtmlVideoPlayer()),
  exit: exitTarget(),
  ready: readyTarget,
  keepAwake: __TARGET__ === "android" ? (on) => declaredGlobal("NoFlexHost")?.keepAwake(on) : undefined,
  awaitSetUp: __TARGET__ === "android" ? awaitSetUpAndroid : undefined,
  // An APK from before the host could listen, or a box with no voice input, can't.
  listen: __TARGET__ === "android" && declaredGlobal("NoFlexHost")?.canListen?.() ? listenAndroid : undefined,
};

export function configureHost(overrides: Partial<Host>): void { Object.assign(host, overrides); }
