// SPDX-License-Identifier: AGPL-3.0-only
//
// What a music session asks the server for, and how the player says what it
// got. Quality is the viewer's per kind of connection; formats are only what
// this browser said it plays; and the output line never claims more than a
// browser does: every browser mixes through its own output at one rate, so
// nothing here is bit-perfect or exclusive. Pure, so the node tests hold it.

export type Network = "wifi" | "cellular";

/** Lowest first. Original asks for the source, not another encoding target. */
export const QUALITIES = [
  { value: "MINIMUM", label: "Data saver" },
  { value: "LOW", label: "Low" },
  { value: "MEDIUM", label: "Normal" },
  { value: "HIGH", label: "Transparent" },
  { value: "OVERKILL", label: "Overkill" },
  { value: "ORIGINAL", label: "Original", hint: "As stored" },
] as const;
export type AudioQuality = typeof QUALITIES[number]["value"];
export const QUALITY_ORDER: readonly string[] = QUALITIES.map((item) => item.value);
export const QUALITY_NOTE = "Transparent aims to sound like the original while using less data.";

/** A cached copy serves requests at its own quality or lower. */
export function servesQuality(kept: string, asked: string): boolean {
  const want = QUALITY_ORDER.indexOf(asked);
  return want >= 0 && QUALITY_ORDER.indexOf(kept) >= want;
}

/** `navigator.connection`, where the browser has it (Chromium only). */
export interface ConnectionInfo { type?: string; effectiveType?: string; saveData?: boolean }

/**
 * Which of the viewer's qualities applies. Only Chromium says what the
 * connection is; a phone on cellular, Data Saver, or a link too slow for
 * lossless counts as mobile data, anything else (or nothing said) as Wi-Fi.
 */
export function networkOf(connection: ConnectionInfo | null | undefined): Network {
  if (!connection) return "wifi";
  if (connection.type === "cellular" || connection.saveData) return "cellular";
  if (connection.effectiveType && ["slow-2g", "2g", "3g"].includes(connection.effectiveType)) return "cellular";
  return "wifi";
}

/** What this browser plays, from `MediaSource.isTypeSupported` and `canPlayType`. */
export interface Support {
  /** Codecs a SourceBuffer takes in fragmented MP4. */
  fmp4: { FLAC: boolean; OPUS: boolean; AAC: boolean; MP3?: boolean };
  /** MP3 frames appended as `audio/mpeg`. */
  mseMp3: boolean;
  /** What an `<audio>` element plays as a whole file. */
  file: { FLAC: boolean; OGG_OPUS: boolean; OGG_VORBIS: boolean; OGG_FLAC: boolean; MP3: boolean; AAC: boolean; ALAC: boolean; WAV: boolean };
}

export interface AudioFormatSupport { container: string; codecs: string[] }

/**
 * What a session may be delivered as, preferred first. A gapless run takes
 * only what a SourceBuffer appends: FLAC or Opus in fMP4 where the browser
 * takes them, else AAC, and MP3 as it's stored. Otherwise whole files the
 * element plays.
 */
export function formatsFor(support: Support, gapless = gaplessPossible(support)): AudioFormatSupport[] {
  const formats: AudioFormatSupport[] = [];
  if (gapless) {
    const fmp4: string[] = (["FLAC", "OPUS", "AAC"] as const).filter((codec) => support.fmp4[codec]);
    // An MP3 goes as it's stored where a SourceBuffer takes MP3 frames (Chrome),
    // else copied into fMP4 where that's taken (Firefox), never encoded again.
    if (!support.mseMp3 && support.fmp4.MP3) fmp4.push("MP3");
    if (fmp4.length) formats.push({ container: "FMP4", codecs: fmp4 });
    if (support.mseMp3) formats.push({ container: "MP3", codecs: ["MP3"] });
    return formats;
  }
  const file = support.file;
  if (file.FLAC) formats.push({ container: "FLAC", codecs: ["FLAC"] });
  const ogg = [file.OGG_OPUS && "OPUS", file.OGG_VORBIS && "VORBIS", file.OGG_FLAC && "FLAC"].filter((codec): codec is string => !!codec);
  if (ogg.length) formats.push({ container: "OGG", codecs: ogg });
  const m4a = [file.AAC && "AAC", file.ALAC && "ALAC"].filter((codec): codec is string => !!codec);
  if (m4a.length) formats.push({ container: "M4A", codecs: m4a });
  if (file.MP3) formats.push({ container: "MP3", codecs: ["MP3"] });
  if (file.WAV) formats.push({ container: "WAV", codecs: ["PCM"] });
  return formats;
}

/** Whether a gapless run can play here: a SourceBuffer takes at least one codec the server writes. */
export const gaplessPossible = (support: Support): boolean => support.fmp4.FLAC || support.fmp4.OPUS || support.fmp4.AAC;

/** `AudioPlaybackOptions` for a session at `quality`. The browser resamples and downmixes itself, so nothing is capped. */
export function audioOptions(quality: AudioQuality, formats: AudioFormatSupport[]): { quality: AudioQuality; formats: AudioFormatSupport[] } {
  return { quality, formats };
}

// ---- what plays, in words ------------------------------------------------------------

const CODEC_LABEL: Record<string, string> = { FLAC: "FLAC", ALAC: "ALAC", OPUS: "Opus", AAC: "AAC", MP3: "MP3", VORBIS: "Vorbis", PCM: "PCM" };

// In the server's encoder order. Each can go in fMP4 or its own whole-file
// container; a format the client can only play directly doesn't count.
const TARGETS = [
  { codec: "OPUS", container: "OGG", rates: { MINIMUM: 32, LOW: 48, MEDIUM: 64, HIGH: 80, OVERKILL: 96 } },
  { codec: "AAC", container: "M4A", rates: { MINIMUM: 48, LOW: 64, MEDIUM: 80, HIGH: 96, OVERKILL: 128 } },
  { codec: "MP3", container: "MP3", rates: { MINIMUM: 64, LOW: 80, MEDIUM: 96, HIGH: 128, OVERKILL: 160 } },
];

/** The target shown under a quality choice, not a claim about any one delivery. */
export function qualityDetail(quality: AudioQuality, formats: readonly AudioFormatSupport[]): string {
  if (quality === "ORIGINAL") return "Source quality · lossless when available";
  for (const { codec, container, rates } of TARGETS) {
    if (formats.some((format) => (format.container === "FMP4" || format.container === container) && format.codecs.includes(codec))) {
      return `Target: ${CODEC_LABEL[codec]} · ${rates[quality]} kb/s per channel`;
    }
  }
  return "No compatible encoding format";
}

/** ffprobe's names for the stored stream. */
const SOURCE_LABEL: Record<string, string> = { flac: "FLAC", alac: "ALAC", opus: "Opus", aac: "AAC", mp3: "MP3", vorbis: "Vorbis", wavpack: "WavPack", ape: "Monkey’s Audio", dsd_lsbf: "DSD", dsd_msbf: "DSD", truehd: "TrueHD" };
const LOSSLESS_SOURCES = /^(flac|alac|wavpack|ape|tta|pcm_|dsd_|truehd|mlp)/;

/** A sample rate as music names it: 44.1, 48, 96, 88.2. */
export function kHz(rate: number): string {
  const value = rate / 1000;
  return Number.isInteger(value) ? String(value) : value.toFixed(1).replace(/\.0$/, "");
}

export interface Format { codec: string; lossless: boolean; sampleRate?: number | null; bitDepth?: number | null; bitrateBps?: number | null }

/** `FLAC 24/96`, `Opus 160`, `MP3 320`, or the bare codec. */
export function formatLabel(format: Format): string {
  const name = CODEC_LABEL[format.codec] ?? SOURCE_LABEL[format.codec.toLowerCase()] ?? (format.codec.startsWith("pcm_") ? "PCM" : format.codec.toUpperCase());
  if (format.lossless && format.bitDepth && format.sampleRate) return `${name} ${format.bitDepth}/${kHz(format.sampleRate)}`;
  if (format.lossless && format.sampleRate) return `${name} ${kHz(format.sampleRate)} kHz`;
  if (!format.lossless && format.bitrateBps) return `${name} ${Math.round(format.bitrateBps / 1000)}`;
  return name;
}

/** The stored stream (`AudioSource`) as a format. */
export function sourceFormat(source: { codec: string; sampleRate?: number | null; bitDepth?: number | null; bitrateBps?: number | null }): Format {
  const lossless = LOSSLESS_SOURCES.test(source.codec.toLowerCase());
  return { codec: source.codec, lossless, sampleRate: source.sampleRate, bitDepth: lossless ? source.bitDepth : null, bitrateBps: source.bitrateBps };
}

/** `AudioDelivery`, as much as the output line reads. */
export interface Delivered {
  route: "DIRECT" | "REMUX" | "TRANSCODE";
  codec: string;
  sampleRate: number;
  bitDepth?: number | null;
  lossless: boolean;
  bitrateBps?: number | null;
  source: { codec: string; sampleRate?: number | null; bitDepth?: number | null; bitrateBps?: number | null };
}

export interface OutputExtras {
  /** The AudioContext's rate, what the browser mixes at. */
  outputRate?: number | null;
  sweetFade?: boolean;
  /** The leveling gain, when leveling is on and knows one. */
  levelDb?: string | null;
  equalizer?: boolean;
  /** Playing on another device: its name. */
  device?: string | null;
}

/**
 * The output line: what's really playing, in the secondary tone. A transcode
 * names what it's from; a rate other than the browser's says it's resampled
 * there; a device elsewhere is named instead of this browser's output.
 */
export function outputLine(delivered: Delivered | null, extras: OutputExtras = {}): string {
  const parts: string[] = [];
  if (delivered) {
    const format = formatLabel(delivered);
    parts.push(format);
    if (delivered.route === "TRANSCODE") parts.push(`from ${formatLabel(sourceFormat(delivered.source))}`);
    if (!extras.device && extras.outputRate) {
      parts.push(extras.outputRate !== delivered.sampleRate ? `resampled by the browser to ${kHz(extras.outputRate)} kHz` : `browser output at ${kHz(extras.outputRate)} kHz`);
    }
  }
  if (extras.device) parts.push(`on ${extras.device}`);
  if (extras.sweetFade) parts.push("Sweet fade");
  if (extras.levelDb) parts.push(extras.levelDb);
  if (extras.equalizer) parts.push("EQ");
  return parts.join(" · ");
}
