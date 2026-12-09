// SPDX-License-Identifier: AGPL-3.0-only
//
// Speaking into a text field, where the browser recognises speech (the Web
// Speech API: Chrome, Edge and Safari; Firefox has none). One dictation at a
// time across the app: starting another stops the first. While it listens,
// the microphone's level is read from its own stream, so the button can move
// with the voice; the recogniser exposes none.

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

function recognitionClass(): RecognitionClass | null {
  if (typeof window === "undefined") return null;
  const scope = window as unknown as { SpeechRecognition?: RecognitionClass; webkitSpeechRecognition?: RecognitionClass };
  return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
}

type Availability = "available" | "downloadable" | "downloading" | "unavailable";

/**
 * Whether this browser can take dictation; where it can't, nothing about it
 * is shown. A browser may define the recogniser and still have nothing behind
 * it (Firefox 161 does, and starts nothing), so where it can say, it's asked.
 */
export const speech = $state<{ supported: boolean }>({ supported: false });

if (typeof window !== "undefined") {
  const Recognition = recognitionClass() as (RecognitionClass & { available?: (options: { langs: string[]; processLocally: boolean }) => Promise<Availability> }) | null;
  if (Recognition && typeof Recognition.available !== "function") speech.supported = true;
  else if (Recognition?.available) {
    Recognition.available({ langs: [navigator.language || "en-US"], processLocally: false })
      .then((answer) => { speech.supported = answer !== "unavailable"; }, () => {});
  }
}

/** What dictation is doing: who's listening, how loud, and what failed. */
export const dictation = $state<{ owner: symbol | null; level: number; error: string | null }>({ owner: null, level: 0, error: null });

interface Session {
  owner: symbol;
  recognition: Recognition;
  stream: MediaStream | null;
  context: AudioContext | null;
  frame: number;
}

let session: Session | null = null;

const MESSAGES: Record<string, string> = {
  "not-allowed": "Microphone access is off for this site.",
  "service-not-allowed": "Speech recognition isn’t available here.",
  "audio-capture": "No microphone was found.",
  network: "Speech recognition needs a connection.",
};

/**
 * Listen for one phrase. `onText` hears the words so far as they're
 * recognised (`final` once the phrase is done); `onEnd` hears that it
 * stopped, whatever stopped it.
 */
export function listen(owner: symbol, onText: (text: string, final: boolean) => void, onEnd: () => void): void {
  const Recognition = recognitionClass();
  if (!Recognition) return;
  stopListening();
  const recognition = new Recognition();
  recognition.lang = navigator.language || "en-US";
  recognition.interimResults = true;
  recognition.continuous = false;
  recognition.maxAlternatives = 1;
  const current: Session = { owner, recognition, stream: null, context: null, frame: 0 };
  session = current;
  dictation.owner = owner;
  dictation.level = 0;
  dictation.error = null;

  recognition.addEventListener("result", (event) => {
    const results = (event as unknown as { results: ArrayLike<{ isFinal: boolean; 0: { transcript: string } }> }).results;
    let text = "";
    let final = true;
    for (let index = 0; index < results.length; index++) {
      text += results[index]![0].transcript;
      final &&= results[index]!.isFinal;
    }
    onText(text.trim(), final);
  });
  recognition.addEventListener("error", (event) => {
    const code = (event as unknown as { error: string }).error;
    // Silence and a stop asked for aren't failures.
    if (code !== "no-speech" && code !== "aborted") dictation.error = MESSAGES[code] ?? "Speech couldn’t be recognised.";
  });
  recognition.addEventListener("end", () => {
    release(current);
    onEnd();
  });
  try {
    recognition.start();
  } catch {
    release(current);
    onEnd();
    return;
  }
  void meter(current);
}

/** Stop listening; what was heard so far still arrives as final. */
export function stopListening(): void {
  session?.recognition.stop();
}

/** Read the microphone's level while `current` listens; without access it simply stays still. */
async function meter(current: Session): Promise<void> {
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true } });
    if (session !== current) { stream.getTracks().forEach((track) => track.stop()); return; }
    current.stream = stream;
    const context = new AudioContext();
    current.context = context;
    // The press that started listening is spent by now; a context made after it may start suspended.
    await context.resume().catch(() => {});
    const analyser = context.createAnalyser();
    analyser.fftSize = 512;
    context.createMediaStreamSource(stream).connect(analyser);
    const samples = new Float32Array(analyser.fftSize);
    let smooth = 0;
    const tick = (): void => {
      if (session !== current) return;
      analyser.getFloatTimeDomainData(samples);
      let sum = 0;
      for (const sample of samples) sum += sample * sample;
      // Speech sits around −30 dBFS RMS; map −60…−10 dB onto 0…1, rising fast and falling slower.
      const db = 10 * Math.log10(sum / samples.length + 1e-12);
      const level = Math.min(1, Math.max(0, (db + 60) / 50));
      smooth = level > smooth ? level * 0.6 + smooth * 0.4 : level * 0.15 + smooth * 0.85;
      dictation.level = smooth;
      current.frame = requestAnimationFrame(tick);
    };
    tick();
  } catch {
    /* no level, the button just breathes */
  }
}

function release(current: Session): void {
  cancelAnimationFrame(current.frame);
  current.stream?.getTracks().forEach((track) => track.stop());
  void current.context?.close().catch(() => {});
  if (session === current) {
    session = null;
    dictation.owner = null;
    dictation.level = 0;
  }
}
