// SPDX-License-Identifier: AGPL-3.0-only
//
// How media and languages are named to viewers: codecs, HDR, audio formats, a
// version's label, a language's name, a player clock. Older TV engines run
// this, so it sticks to ES2020 and doesn't count on Intl.DisplayNames.

import { frameLabel } from "./quality";

export function titleCase(value = ""): string {
  return value.toLowerCase().split("_").join(" ").replace(/\b\w/g, (letter) => letter.toUpperCase());
}

/** A running time at a glance: "1h 52m", "45m". */
export function runtime(milliseconds?: number | null): string {
  if (!milliseconds) return "";
  const minutes = Math.round(milliseconds / 60000);
  return minutes >= 60 ? `${Math.floor(minutes / 60)}h ${minutes % 60}m` : `${minutes}m`;
}

/** Player-style clock: "4:05", "1:02:03". */
export function timecode(milliseconds: number): string {
  const total = Math.max(0, Math.floor(milliseconds / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = String(total % 60).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}` : `${minutes}:${seconds}`;
}

const CODEC_NAMES: Record<string, string> = {
  h264: "H.264", h265: "HEVC", hevc: "HEVC", av1: "AV1", vp9: "VP9", vp8: "VP8", mpeg1: "MPEG-1", mpeg1video: "MPEG-1", mpeg2: "MPEG-2", mpeg2video: "MPEG-2",
  mpeg4: "MPEG-4", msmpeg4: "MS MPEG-4", wmv: "WMV", vc1: "VC-1", h263: "H.263", vvc: "VVC", prores: "ProRes", dnxhd: "DNxHD", mjpeg: "Motion JPEG",
  real_video: "RealVideo", theora: "Theora", other: "Other",
};

/** A codec enum or ffprobe name as viewers know it: `H265` → "HEVC". */
export function codecName(code?: string | null): string {
  const name = String(code ?? "").toLowerCase();
  return CODEC_NAMES[name] ?? name.toUpperCase();
}

/** A probed video stream's codec: ffprobe's own name when the server's set doesn't name it. */
export function probedCodec(video: any): string {
  return video?.codec === "other" && video?.codec_name ? video.codec_name : String(video?.codec ?? "");
}

/** A level in the server's (ffprobe's) units: H.264 ×10, HEVC ×30, AV1 `seq_level_idx`. */
export function levelName(codec?: string | null, level?: number | null): string | null {
  if (level == null || level <= 0) return null;
  const name = String(codec ?? "").toLowerCase();
  return name === "h264" ? `L${level / 10}` : name === "h265" || name === "hevc" ? `L${Math.round(level / 3) / 10}` : `L${level}`;
}

/** A profile enum as it's usually written: `HEVC_MAIN10` → "Main 10". */
export function profileName(profile?: string | null): string {
  if (!profile) return "";
  return profile.replace(/^(H264|HEVC|AV1|VP9)_/i, "").replace(/(\D)(\d+)$/, "$1 $2").replace(/_/g, " ").toLowerCase().replace(/^\w/, (c) => c.toUpperCase());
}

/** What HDR a probed video stream carries, as viewers name it; "" for SDR. */
export function dynamicRange(video: any): string {
  const transfer = String(video?.transfer ?? "").toLowerCase();
  return video?.dovi_profile != null ? "Dolby Vision" : transfer === "pq" ? "HDR10" : transfer === "hlg" ? "HLG" : "";
}

const AUDIO_NAMES: Record<string, string> = { aac: "AAC", ac3: "AC-3", eac3: "E-AC-3", truehd: "TrueHD", dts: "DTS", flac: "FLAC", opus: "Opus", vorbis: "Vorbis", mp3: "MP3", pcm_s16le: "PCM", pcm_s24le: "PCM" };
const CHANNEL_NAMES: Record<number, string> = { 1: "Mono", 2: "Stereo", 6: "5.1", 8: "7.1" };

/** An audio track's format as viewers name it, e.g. "E-AC-3 5.1". */
export function audioFormat(track: any): string {
  const codec = String(track?.codec ?? "").toLowerCase();
  return [AUDIO_NAMES[codec] ?? codec.toUpperCase(), CHANNEL_NAMES[track?.channels] ?? (track?.channels ? `${track.channels} ch` : "")].filter(Boolean).join(" ");
}

/** What a file's picture and chosen sound are, in a few badges: resolution, codec, HDR, audio. */
export function techBadges(probe: any, audio: any): string[] {
  const video = probe?.video;
  const tier = frameLabel(video?.width, video?.height) ?? "";
  return [tier, video ? codecName(probedCodec(video)) : "", video ? dynamicRange(video) : "", audio ? audioFormat(audio) : ""].filter(Boolean);
}

/**
 * A media file's version as viewers name it, from its ffprobe report:
 * "4K · HEVC · HDR10", "1080p · AV1". Null when the probe has no video.
 */
export function versionLabel(probe: any): string | null {
  const video = probe?.video;
  const tier = frameLabel(video?.width, video?.height);
  if (!tier) return null;
  return [tier, codecName(probedCodec(video)), dynamicRange(video)].filter(Boolean).join(" · ");
}

const ISO639_2: Record<string, string> = { eng: "en", spa: "es", fre: "fr", fra: "fr", ger: "de", deu: "de", ita: "it", jpn: "ja", kor: "ko", chi: "zh", zho: "zh", por: "pt", rus: "ru", dut: "nl", nld: "nl", swe: "sv", nor: "no", dan: "da", fin: "fi", pol: "pl", tur: "tr", ara: "ar", hin: "hi" };

/** A language tag in the one spelling used to compare them: `eng` and `EN` → `en`. */
export function languageCode(code: string): string {
  const lower = code.trim().toLowerCase();
  return ISO639_2[lower] ?? lower;
}

// Older TV engines have no Intl.DisplayNames, so the commonest names travel with the code.
const LANGUAGE_NAMES: Record<string, string> = { en: "English", es: "Spanish", fr: "French", de: "German", it: "Italian", ja: "Japanese", ko: "Korean", zh: "Chinese", pt: "Portuguese", ru: "Russian", nl: "Dutch", sv: "Swedish", no: "Norwegian", da: "Danish", fi: "Finnish", pl: "Polish", tr: "Turkish", ar: "Arabic", hi: "Hindi" };
const displayNames = (() => { try { return new (Intl as any).DisplayNames(undefined, { type: "language" }); } catch { return null; } })();

/** "en" / "eng" / "pt-BR" → "English" / "Portuguese (Brazil)"; unknown codes come back uppercased. */
export function languageName(code?: string | null): string {
  if (!code) return "";
  const normal = languageCode(code);
  try { return displayNames?.of(normal) ?? LANGUAGE_NAMES[normal] ?? code.toUpperCase(); } catch { return LANGUAGE_NAMES[normal] ?? code.toUpperCase(); }
}

/**
 * A time of day as the viewer's clock reads it: "9:33 PM", or "21:33" with
 * `hour12` false. Left undefined, the locale decides.
 */
export function clockTime(at: Date | number, hour12?: boolean): string {
  const when = new Date(at);
  try {
    return new Intl.DateTimeFormat(undefined, hour12 == null ? { hour: "numeric", minute: "2-digit" } : { hour: "numeric", minute: "2-digit", hour12 }).format(when);
  } catch {
    // Engines without Intl: a 24-hour clock reads right in every locale.
    return `${when.getHours()}:${String(when.getMinutes()).padStart(2, "0")}`;
  }
}

/**
 * When something ends with `remainingMs` of it left, played from `now` at
 * `rate`: "Ends at 9:33 PM". Empty when there's nothing left to play.
 */
export function endsAt(remainingMs: number | null | undefined, now: number, rate = 1, hour12?: boolean): string {
  if (!remainingMs || remainingMs <= 0) return "";
  return `Ends at ${clockTime(now + remainingMs / (rate > 0 ? rate : 1), hour12)}`;
}
