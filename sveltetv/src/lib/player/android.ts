// SPDX-License-Identifier: AGPL-3.0-only
//
// What this Android box can play through ExoPlayer, as the server's
// ClientCapabilities. The host lists its decoders, its display's HDR formats and
// what its HDMI output passes through (Capabilities.java); this decides what they
// add up to, in the same shapes as the browsers' probe and the Apple host's.

import type { AudioCodec, AudioCodecSupport, ClientCapabilities, VideoCodec, VideoCodecSupport, VideoProfile, VideoRange } from "$codecs";

export interface VideoDecoder {
  codec: VideoCodec;
  name: string;
  hardware: boolean;
  profiles: VideoProfile[];
  maxLevel: number | null;
  tenBit: boolean;
  hdr10Plus: boolean;
  maxWidth?: number;
  maxHeight?: number;
  maxPixels?: number;
}

export interface AudioDecoder { codec: AudioCodec; name: string; maxChannels: number }

export interface AndroidFacts {
  sdk: number;
  model: string;
  video: VideoDecoder[];
  /** Dolby Vision profiles some decoder takes: 5, 7, 8, 9, 10. */
  dolbyVision: number[];
  /** What the display shows, less what the viewer turned off. */
  hdr: ("HDR10" | "HLG" | "HDR10_PLUS" | "DOLBY_VISION")[];
  audio: AudioDecoder[];
  passthrough: { codecs: AudioCodec[]; atmos: boolean; maxChannels: number };
}

// Best first, as the browsers' probe lists them.
const PROFILE_ORDER: VideoProfile[] = [
  "H264_HIGH10", "H264_HIGH", "H264_MAIN", "H264_CONSTRAINED_BASELINE", "H264_BASELINE",
  "HEVC_MAIN10", "HEVC_MAIN", "AV1_PROFESSIONAL", "AV1_HIGH", "AV1_MAIN",
  "VP9_PROFILE3", "VP9_PROFILE2", "VP9_PROFILE1", "VP9_PROFILE0",
];

// What fragmented MP4 and TS segments carry, as the server's `carries_audio` has it.
const FMP4_AUDIO: AudioCodec[] = ["AAC", "AC3", "EAC3", "MP3", "OPUS", "FLAC"];
const TS_AUDIO: AudioCodec[] = ["AAC", "MP3", "AC3", "EAC3"];

/**
 * Dolby Vision decoders tone-map for the panel themselves, but only a display that
 * takes Dolby Vision gets their output right; elsewhere the server strips it and the
 * base layer plays.
 */
function dolbyVisionRanges(codec: VideoCodec, facts: AndroidFacts): VideoRange[] {
  if (!facts.hdr.includes("DOLBY_VISION")) return [];
  const has = (profile: number) => facts.dolbyVision.includes(profile);
  const ranges: VideoRange[] = [];
  if (codec === "H265") {
    if (has(5)) ranges.push("DOVI");
    if (has(8)) ranges.push("DOVI_WITH_HDR10", "DOVI_WITH_SDR", "DOVI_WITH_HLG");
    // UHD Blu-ray's dual layer, which few decoders that take profile 8 take.
    if (has(7)) ranges.push("DOVI_WITH_EL");
  } else if (codec === "AV1" && has(10)) {
    ranges.push("DOVI", "DOVI_WITH_SDR", "DOVI_WITH_HLG", "DOVI_WITH_HDR10");
  } else if (codec === "H264" && has(9)) {
    ranges.push("DOVI_WITH_SDR");
  }
  return ranges;
}

function videoSupport(codec: VideoCodec, facts: AndroidFacts): VideoCodecSupport | null {
  // Only H.264 is light enough to decode in software at the sizes a TV plays.
  const decoders = facts.video.filter((decoder) => decoder.codec === codec && (decoder.hardware || codec === "H264"));
  if (!decoders.length) return null;
  const profiles = PROFILE_ORDER.filter((profile) => decoders.some((decoder) => decoder.profiles.includes(profile)));
  const most = (pick: (decoder: VideoDecoder) => number | null | undefined) => {
    const values = decoders.map(pick).filter((value): value is number => value != null && value > 0);
    return values.length ? Math.max(...values) : null;
  };
  const tenBit = decoders.some((decoder) => decoder.tenBit);
  const ranges: VideoRange[] = ["SDR"];
  if (tenBit && facts.hdr.includes("HDR10")) ranges.push("HDR10");
  if (tenBit && facts.hdr.includes("HDR10_PLUS") && decoders.some((decoder) => decoder.hdr10Plus)) ranges.push("HDR10_PLUS");
  if (tenBit && facts.hdr.includes("HLG")) ranges.push("HLG");
  ranges.push(...dolbyVisionRanges(codec, facts));
  return {
    codec,
    profiles,
    maxLevel: most((decoder) => decoder.maxLevel),
    maxBitDepth: codec === "VP8" ? 8 : tenBit ? 10 : 8,
    maxWidth: most((decoder) => decoder.maxWidth),
    maxHeight: most((decoder) => decoder.maxHeight),
    maxPixels: most((decoder) => decoder.maxPixels),
    videoRanges: ranges,
  };
}

function audioSupport(facts: AndroidFacts, shapingDialogue: boolean): AudioCodecSupport[] {
  const codecs = new Map<AudioCodec, number>();
  for (const decoder of facts.audio) codecs.set(decoder.codec, Math.max(codecs.get(decoder.codec) ?? 0, decoder.maxChannels));
  // Passed through, the TV or receiver decodes it: as many channels as the output carries,
  // and E-AC-3's Atmos objects ride along. Sound shaped for dialogue boost is decoded here,
  // so what only passes through is the server's to convert.
  for (const codec of shapingDialogue ? [] : facts.passthrough.codecs) codecs.set(codec, Math.max(codecs.get(codec) ?? 0, facts.passthrough.maxChannels, 2));
  return [...codecs].map(([codec, maxChannels]) => ({ codec, maxChannels: Math.max(2, maxChannels) }));
}

/** `shapingDialogue`: while the player shapes the sound for dialogue boost, which nothing passed through can be. */
export function androidCapabilities(facts: AndroidFacts, shapingDialogue = false): ClientCapabilities {
  const videoCodecs = (["H264", "H265", "AV1", "VP9", "VP8"] as VideoCodec[])
    .map((codec) => videoSupport(codec, facts))
    .filter((support): support is VideoCodecSupport => !!support);
  const audioCodecs = audioSupport(facts, shapingDialogue);
  const video = (allowed: VideoCodec[]) => videoCodecs.map((support) => support.codec).filter((codec) => allowed.includes(codec));
  const audio = (allowed: AudioCodec[]) => audioCodecs.map((support) => support.codec).filter((codec) => allowed.includes(codec));
  const has = (codec: AudioCodec) => audioCodecs.some((support) => support.codec === codec);
  // The containers the WebView played too; Matroska stays with the server.
  const directPlay = [
    { container: "mp4", videoCodecs: video(["H264", "H265", "AV1", "VP9"]), audioCodecs: audio(["AAC", "AC3", "EAC3", "MP3", "OPUS", "FLAC", "TRUEHD", "DTS"]) },
    { container: "webm", videoCodecs: video(["VP8", "VP9", "AV1"]), audioCodecs: audio(["OPUS", "VORBIS"]) },
    ...(has("MP3") ? [{ container: "mp3", videoCodecs: [], audioCodecs: ["MP3" as AudioCodec] }] : []),
    ...(has("FLAC") ? [{ container: "flac", videoCodecs: [], audioCodecs: ["FLAC" as AudioCodec] }] : []),
    ...(has("VORBIS") || has("OPUS") ? [{ container: "ogg", videoCodecs: [], audioCodecs: audio(["VORBIS", "OPUS", "FLAC"]) }] : []),
    { container: "wav", videoCodecs: [], audioCodecs: ["PCM" as AudioCodec] },
  ];
  return {
    directPlay,
    hls: [
      { segmentContainer: "FMP4", videoCodecs: video(["H264", "H265", "AV1", "VP9"]), audioCodecs: audio(FMP4_AUDIO) },
      { segmentContainer: "TS", videoCodecs: video(["H264"]), audioCodecs: audio(TS_AUDIO) },
    ],
    videoCodecs,
    audioCodecs,
    subtitleCodecs: ["WEB_VTT"],
    maxHeight: null,
    maxBitrateBps: null,
  };
}

let cached: Promise<AndroidFacts> | null = null;

/** This box's capabilities, its facts asked of the host once. */
export function nativeCapabilities(shapingDialogue = false): Promise<ClientCapabilities> {
  cached ??= Promise.resolve().then(() => {
    const facts = (globalThis as any).NoFlexHost.capabilities();
    if (!facts) throw new Error("The TV couldn’t list its decoders.");
    return JSON.parse(facts) as AndroidFacts;
  }).catch((cause) => { cached = null; throw cause; });
  return cached.then((facts) => androidCapabilities(facts, shapingDialogue));
}
