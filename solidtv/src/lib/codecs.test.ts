// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { probeCapabilities, type ProbeEnv } from "$codecs";

describe("probeCapabilities", () => {
  // A device taking AV1 and AV1 Dolby Vision, whose display presents HDR.
  const wellFormed = (type: string) => /^video\/(mp4|webm); codecs="av01\.[^"]*"$|^video\/mp4; codecs="dav1\.[^"]*"$/.test(type);
  const env = (hdrDisplay: boolean): ProbeEnv => ({
    canPlay: wellFormed,
    mse: wellFormed,
    nativeHls: false,
    decodes: async () => ({ supported: true, smooth: true }),
    hdrDisplay,
    matroska: false,
    textTracks: true,
  });

  it("finds the HDR and Dolby Vision ranges a device decodes", async () => {
    const av1 = (await probeCapabilities(env(true))).videoCodecs.find((v) => v.codec === "AV1");
    expect(av1?.videoRanges).toEqual(expect.arrayContaining(["SDR", "HDR10", "HDR10_PLUS", "HLG", "DOVI", "DOVI_WITH_HDR10"]));
  });

  it("leaves HDR10 to the server's tone map where nothing presents it", async () => {
    const av1 = (await probeCapabilities(env(false))).videoCodecs.find((v) => v.codec === "AV1");
    expect(av1?.videoRanges).not.toContain("HDR10");
  });
});
