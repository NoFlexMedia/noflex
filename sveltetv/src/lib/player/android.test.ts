// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { androidCapabilities, type AndroidFacts } from "$lib/player/android.js";

// A MediaTek Google TV with a Dolby Vision panel: profiles 5, 8, 9 and 10, but no 7.
const tv: AndroidFacts = {
  sdk: 34,
  model: "TCL Smart TV",
  video: [
    { codec: "H264", name: "c2.mtk.avc.decoder", hardware: true, profiles: ["H264_BASELINE", "H264_MAIN", "H264_HIGH"], maxLevel: 52, tenBit: false, hdr10Plus: false, maxWidth: 4096, maxHeight: 2304, maxPixels: 3840 * 2160 },
    { codec: "H265", name: "c2.mtk.hevc.decoder", hardware: true, profiles: ["HEVC_MAIN", "HEVC_MAIN10"], maxLevel: 156, tenBit: true, hdr10Plus: true, maxWidth: 4096, maxHeight: 2304, maxPixels: 3840 * 2160 },
    { codec: "AV1", name: "c2.mtk.av1.decoder", hardware: true, profiles: ["AV1_MAIN"], maxLevel: 13, tenBit: true, hdr10Plus: false, maxWidth: 4096, maxHeight: 2304, maxPixels: 3840 * 2160 },
    { codec: "VP9", name: "c2.android.vp9.decoder", hardware: false, profiles: ["VP9_PROFILE0", "VP9_PROFILE2"], maxLevel: 52, tenBit: true, hdr10Plus: false, maxWidth: 2048, maxHeight: 2048, maxPixels: 1920 * 1080 },
  ],
  dolbyVision: [5, 8, 9, 10],
  hdr: ["HDR10", "HLG", "HDR10_PLUS", "DOLBY_VISION"],
  audio: [
    { codec: "AAC", name: "c2.android.aac.decoder", maxChannels: 8 },
    { codec: "EAC3", name: "c2.dolby.eac3.decoder", maxChannels: 8 },
    { codec: "OPUS", name: "c2.android.opus.decoder", maxChannels: 8 },
  ],
  passthrough: { codecs: ["AC3", "EAC3", "TRUEHD"], atmos: true, maxChannels: 8 },
};

const ranges = (facts: AndroidFacts, codec: string) => androidCapabilities(facts).videoCodecs.find((support) => support.codec === codec)?.videoRanges;

describe("androidCapabilities", () => {
  it("reports each Dolby Vision profile on the codec that carries it", () => {
    expect(ranges(tv, "H265")).toEqual(["SDR", "HDR10", "HDR10_PLUS", "HLG", "DOVI", "DOVI_WITH_HDR10", "DOVI_WITH_SDR", "DOVI_WITH_HLG"]);
    expect(ranges(tv, "AV1")).toEqual(["SDR", "HDR10", "HLG", "DOVI", "DOVI_WITH_SDR", "DOVI_WITH_HLG", "DOVI_WITH_HDR10"]);
    expect(ranges(tv, "H264")).toEqual(["SDR", "DOVI_WITH_SDR"]);
  });

  it("reports profile 7 only where a decoder takes it", () => {
    expect(ranges(tv, "H265")).not.toContain("DOVI_WITH_EL");
    expect(ranges({ ...tv, dolbyVision: [7, 8] }, "H265")).toEqual(expect.arrayContaining(["DOVI_WITH_EL", "DOVI_WITH_HDR10"]));
  });

  it("reports what the display can't show as nothing past SDR", () => {
    const sdr = { ...tv, hdr: [] };
    expect(ranges(sdr, "H265")).toEqual(["SDR"]);
    expect(ranges(sdr, "AV1")).toEqual(["SDR"]);
    // An HDR10 panel without Dolby Vision: the server strips it and the base plays.
    expect(ranges({ ...tv, hdr: ["HDR10"] }, "H265")).toEqual(["SDR", "HDR10"]);
  });

  it("leaves software decoding of the heavy codecs to the server", () => {
    const capabilities = androidCapabilities(tv);
    expect(capabilities.videoCodecs.map((support) => support.codec)).toEqual(["H264", "H265", "AV1"]);
    expect(capabilities.hls[0]).toEqual({ segmentContainer: "FMP4", videoCodecs: ["H264", "H265", "AV1"], audioCodecs: ["AAC", "EAC3", "OPUS", "AC3"] });
    const emulator: AndroidFacts = { ...tv, video: [{ ...tv.video[0]!, name: "c2.android.avc.decoder", hardware: false }], dolbyVision: [], hdr: [] };
    expect(androidCapabilities(emulator).videoCodecs.map((support) => support.codec)).toEqual(["H264"]);
  });

  it("counts what passes through to the TV or a receiver", () => {
    const capabilities = androidCapabilities(tv);
    expect(capabilities.audioCodecs).toEqual(expect.arrayContaining([{ codec: "AC3", maxChannels: 8 }, { codec: "TRUEHD", maxChannels: 8 }]));
    expect(capabilities.directPlay.find((profile) => profile.container === "mp4")?.audioCodecs).toContain("TRUEHD");
    // Neither segment container carries TrueHD.
    expect(capabilities.hls.flatMap((profile) => profile.audioCodecs)).not.toContain("TRUEHD");
    expect(capabilities.directPlay.map((profile) => profile.container)).not.toContain("mkv");
  });

  it("leaves what only passes through to the server while shaping dialogue", () => {
    const shaping = androidCapabilities(tv, true);
    expect(shaping.audioCodecs.map((support) => support.codec)).toEqual(["AAC", "EAC3", "OPUS"]);
    // E-AC-3 still plays here, as decoded sound, at what the decoder takes.
    expect(shaping.audioCodecs).toContainEqual({ codec: "EAC3", maxChannels: 8 });
    expect(shaping.directPlay.find((profile) => profile.container === "mp4")?.audioCodecs).not.toContain("TRUEHD");
  });
});
