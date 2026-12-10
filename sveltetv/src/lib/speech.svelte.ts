// SPDX-License-Identifier: AGPL-3.0-only
//
// Dictation into a text field (DESIGN.md Voice input), through whatever
// recognises speech here: the Android host's recognizer (`host.dictation`), or
// the Web Speech API in a browser. One phrase at a time across the app;
// starting another stops the first. Only `VoiceButton` listens: a field takes
// dictation by drawing one.
//
// While a phrase is being heard, Back drops it wherever focus is, before the
// scene sees the key, and the remote's search or microphone key starts one in
// the field in front (`claimVoiceKeys`).

import { host, type DictationEvent, type HostDictation } from "$lib/host.js";

type Recognition = EventTarget & {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  maxAlternatives: number;
  start(): void;
  stop(): void;
  abort(): void;
};
type RecognitionClass = new () => Recognition;

const MESSAGES: Record<string, string> = {
  "not-allowed": "Microphone access is off for this app.",
  "service-not-allowed": "Speech recognition isn’t available here.",
  "audio-capture": "No microphone was found.",
  network: "Voice input needs a connection.",
};

/** The Web Speech API as a host's dictation: words as they're heard, no level. */
export function webSpeech(Recognition: RecognitionClass): HostDictation {
  let current: Recognition | null = null;
  return {
    live: true,
    start(_prompt, listener) {
      current?.abort();
      const recognition = new Recognition();
      current = recognition;
      recognition.lang = navigator.language || "en-US";
      recognition.interimResults = true;
      recognition.continuous = false;
      recognition.maxAlternatives = 1;
      let error: string | null = null;
      recognition.addEventListener("start", () => listener({ type: "ready" }));
      recognition.addEventListener("result", (event) => {
        const results = (event as unknown as { results: ArrayLike<{ isFinal: boolean; 0: { transcript: string } }> }).results;
        let text = "";
        let final = true;
        for (let index = 0; index < results.length; index++) {
          text += results[index]![0].transcript;
          final = final && results[index]!.isFinal;
        }
        listener({ type: "text", text: text.trim(), final });
      });
      recognition.addEventListener("error", (event) => {
        const code = (event as unknown as { error: string }).error;
        // Silence and a stop asked for aren't failures.
        if (code !== "no-speech" && code !== "aborted") error = MESSAGES[code] ?? "Speech couldn’t be recognised.";
      });
      recognition.addEventListener("end", () => {
        if (current === recognition) current = null;
        listener({ type: "end", error });
      });
      try {
        recognition.start();
      } catch {
        current = null;
        listener({ type: "end", error: "Voice input couldn’t start." });
      }
    },
    stop: () => current?.stop(),
    cancel: () => current?.abort(),
  };
}

function browserDictation(): HostDictation | undefined {
  if (__TARGET__ !== "browser" || typeof window === "undefined") return undefined;
  const scope = window as unknown as { SpeechRecognition?: RecognitionClass; webkitSpeechRecognition?: RecognitionClass };
  const Recognition = scope.SpeechRecognition ?? scope.webkitSpeechRecognition;
  return Recognition ? webSpeech(Recognition) : undefined;
}

let engine: HostDictation | undefined;
/** What recognises speech here, decided once the host is configured. */
function recognizer(): HostDictation | undefined {
  engine ??= host.dictation ?? browserDictation();
  return engine;
}

/** Whether dictation can be offered at all; where it can't, nothing about it shows. */
export const canDictate = (): boolean => !!recognizer();

/** Who's listening, how loud, and whether words arrive as they're heard. */
export const dictation = $state<{ owner: symbol | null; level: number; live: boolean }>({ owner: null, level: 0, live: false });

interface Listening {
  owner: symbol;
  onText: (text: string, final: boolean) => void;
  onEnd: (error: string | null, dropped: boolean) => void;
  cancelled: boolean;
}
let session: Listening | null = null;

const BACK_KEYS = new Set(["Back", "GoBack", "BrowserBack", "Escape"]);
const BACK_CODES = new Set([461, 10009, 27]);
function backDrops(event: KeyboardEvent): void {
  if (!session || event.type !== "keydown") return;
  if (!BACK_KEYS.has(event.key) && !BACK_CODES.has(event.keyCode)) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  if (!event.repeat) cancelListening();
}

function heard(current: Listening, event: DictationEvent): void {
  if (session !== current) return;
  switch (event.type) {
    case "ready": break;
    case "level": dictation.level = event.level; break;
    case "text": if (!current.cancelled) current.onText(event.text, event.final); break;
    case "end": {
      session = null;
      dictation.owner = null;
      dictation.level = 0;
      window.removeEventListener("keydown", backDrops, true);
      current.onEnd(current.cancelled ? null : event.error, current.cancelled);
      break;
    }
  }
}

/**
 * Listen for one phrase as `owner`. `onText` hears the words so far
 * (`final` once the phrase is done); `onEnd` hears that it stopped, with
 * what failed, if anything did, and whether Back dropped it.
 */
export function listen(owner: symbol, prompt: string, onText: (text: string, final: boolean) => void, onEnd: (error: string | null, dropped: boolean) => void): void {
  const engine = recognizer();
  if (!engine) return;
  if (session) cancelListening();
  const current: Listening = { owner, onText, onEnd, cancelled: false };
  session = current;
  dictation.owner = owner;
  dictation.level = 0;
  dictation.live = engine.live;
  window.addEventListener("keydown", backDrops, true);
  engine.start(prompt, (event) => heard(current, event));
}

/** Stop listening; what was heard so far still arrives. */
export function stopListening(): void {
  if (session) recognizer()?.stop();
}

/** Stop listening and drop what was heard: Back while listening. */
export function cancelListening(): void {
  const current = session;
  if (!current) return;
  current.cancelled = true;
  recognizer()?.cancel();
}

// ---- the remote's search or microphone key ------------------------------------------------

const claims: { owner: symbol; start: () => void }[] = [];
let keyListening = false;

function voiceKey(event: KeyboardEvent): void {
  if (event.type !== "keydown" || event.key !== "BrowserSearch") return;
  const claim = claims[claims.length - 1];
  if (!claim) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  if (event.repeat) return;
  if (dictation.owner === claim.owner) stopListening();
  else claim.start();
}

function syncVoiceKeys(): void {
  const take = claims.length > 0;
  recognizer()?.takeVoiceKeys?.(take);
  if (take && !keyListening) window.addEventListener("keydown", voiceKey, true);
  else if (!take && keyListening) window.removeEventListener("keydown", voiceKey, true);
  keyListening = take;
}

/**
 * While the field `owner` dictates into is the one being typed in, the
 * remote's search or microphone key starts (or stops) dictation there. The
 * last field to claim it has it; the returned function lets go.
 */
export function claimVoiceKeys(owner: symbol, start: () => void): () => void {
  if (!recognizer()) return () => {};
  const claim = { owner, start };
  claims.push(claim);
  syncVoiceKeys();
  return () => {
    const at = claims.indexOf(claim);
    if (at >= 0) claims.splice(at, 1);
    syncVoiceKeys();
  };
}

/** Words heard after what was typed, with a space between. */
export const joinDictated = (typed: string, said: string): string => {
  const before = typed.trimEnd();
  return before && said ? `${before} ${said}` : before || said;
};
