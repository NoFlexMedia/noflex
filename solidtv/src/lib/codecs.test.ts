// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { mapsHdrToSdr, probeCapabilities, type ProbeEnv } from "$codecs";

const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";
const chromium = (platform: string, mobile = false) => ({ brands: [{ brand: "Chromium" }, { brand: "Google Chrome" }], mobile, platform });
const NVIDIA = "ANGLE (NVIDIA Corporation, NVIDIA GeForce RTX 4090/PCIe/SSE2, OpenGL 4.5.0)";

describe("mapsHdrToSdr", () => {
  it.each([
    ["desktop Chromium on a GPU", { userAgent: LINUX, userAgentData: chromium("Linux") }, NVIDIA, true],
    ["Brave", { userAgent: LINUX, userAgentData: { ...chromium("Windows"), brands: [{ brand: "Chromium" }, { brand: "Brave" }] } }, NVIDIA, true],
    // Software compositing presents the PQ signal untouched.
    ["SwiftShader", { userAgent: LINUX, userAgentData: chromium("Linux") }, "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver-5.0.0)", false],
    ["no WebGL", { userAgent: LINUX, userAgentData: chromium("Linux") }, null, false],
    ["Firefox", { userAgent: "Mozilla/5.0 (X11; Linux x86_64; rv:160.0) Gecko/20100101 Firefox/160.0" }, NVIDIA, false],
    ["Chrome on Android", { userAgent: LINUX, userAgentData: chromium("Android", true) }, NVIDIA, false],
    // webOS reports a Linux desktop to client hints; its video is a hardware plane.
    ["webOS", { userAgent: "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/108.0.0.0 Safari/537.36", userAgentData: chromium("Linux") }, NVIDIA, false],
  ])("%s", (_, hints, renderer, expected) => {
    expect(mapsHdrToSdr(hints, () => renderer)).toBe(expected);
  });
});

describe("probeCapabilities", () => {
  // A device taking AV1 and AV1 Dolby Vision, whose display presents HDR.
  const wellFormed = (type: string) => /^video\/(mp4|webm); codecs="av01\.[^"]*"$|^video\/mp4; codecs="dav1\.[^"]*"$/.test(type);
  const env = (presentsHdr: boolean): ProbeEnv => ({
    canPlay: wellFormed,
    mse: wellFormed,
    nativeHls: false,
    decodes: async () => ({ supported: true, smooth: true }),
    presentsHdr,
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
