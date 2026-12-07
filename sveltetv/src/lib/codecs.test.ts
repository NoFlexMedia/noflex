// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, describe, expect, it, vi } from "vitest";
import { mapsHdrToSdr, probeCapabilities, type DecodingConfig, type ProbeEnv } from "$codecs";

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

describe("webOS Dolby Vision", () => {
  const key = "tv.config.supportDolbyHDRContents";
  const reply = (flag: unknown, returnValue = true) => JSON.stringify({ returnValue, configs: { [key]: flag } });
  const hevc = (type: string) => /^video\/mp4; codecs="hvc1\.[12]\.[46]\.L(30|60|63|90|93|120)\.B0"$/.test(type);
  const p5 = 'video/mp4; codecs="dvh1.05.04"';
  const hlsP5 = "video/mp4;codecs=dvh1.05.04";
  const hevc1080p = (video: DecodingConfig["video"]) => !!video && hevc(video.contentType) && video.width <= 1920 && video.height <= 1080;

  function browser(reply?: string, { file = hevc, mse, decodes, userAgent = "Mozilla/5.0 (Web0S; Linux/SmartTV)" }: {
    file?: (type: string) => boolean;
    mse?: (type: string) => boolean;
    decodes?: (config: DecodingConfig) => Promise<{ supported: boolean; smooth: boolean }>;
    userAgent?: string;
  } = {}) {
    const call = vi.fn(function (this: Bridge, _uri: string, _payload: string) {
      if (reply !== undefined) this.onservicecallback?.(reply);
    });
    const cancel = vi.fn();
    let bridge: Bridge | undefined;
    class Bridge {
      onservicecallback: ((response: string) => void) | null = null;
      call = call;
      cancel = cancel;
      constructor() { bridge = this; }
    }
    vi.stubGlobal("window", { PalmServiceBridge: Bridge, MediaSource: mse && { isTypeSupported: mse } });
    vi.stubGlobal("navigator", { userAgent, mediaCapabilities: decodes && { decodingInfo: decodes } });
    vi.stubGlobal("document", { createElement: (tag: string) => tag === "video" ? { canPlayType: (type: string) => file(type) ? "probably" : "" } : {} });
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    return { call, cancel, get bridge() { return bridge; } };
  }

  async function ranges() {
    const { clientCapabilities } = await import("$codecs");
    return (await clientCapabilities()).videoCodecs.find((v) => v.codec === "H265")?.videoRanges;
  }

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("reads LG's flag once and uses file decoding evidence for p5 but not p8", async () => {
    const decodes = vi.fn(async ({ type, video }: DecodingConfig) => ({ supported: type === "file" && (hevc1080p(video) || video?.contentType === p5), smooth: true }));
    const request = browser(reply(true), { decodes, userAgent: "Mozilla/5.0 (webos; Linux/SmartTV)" });
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
    expect(decodes).toHaveBeenCalledWith(expect.objectContaining({ type: "file", video: expect.objectContaining({ contentType: p5, width: 1920, height: 1080 }) }));
    expect(request.call).toHaveBeenCalledExactlyOnceWith("luna://com.webos.service.config/getConfigs", JSON.stringify({ configNames: [key] }));
    expect(request.cancel).toHaveBeenCalledTimes(1);
    expect(request.bridge?.onservicecallback).toBeNull();
  });

  it("does not advertise file Dolby Vision below the overall HEVC limit", async () => {
    browser(reply(true), { decodes: async ({ video }) => ({ supported: hevc1080p(video) || (video?.contentType === p5 && video.width <= 1280), smooth: true }) });
    expect(await ranges()).toEqual(["SDR"]);
  });

  it("requires MSE to accept the manifest's dvh1, not just dvhe or file MIME", async () => {
    const decodes = vi.fn(async () => ({ supported: true, smooth: true }));
    browser(reply(true), {
      file: (type) => hevc(type) || type === p5,
      mse: (type) => hevc(type) || type === "video/mp4;codecs=dvhe.05.04",
      decodes,
    });
    expect(await ranges()).toEqual(["SDR", "HDR10", "HDR10_PLUS", "HLG"]);
    expect(decodes).not.toHaveBeenCalledWith(expect.objectContaining({ video: expect.objectContaining({ contentType: expect.stringMatching(/dv[he]/) }) }));
  });

  it("accepts the exact Dolby Vision codec that MSE supports", async () => {
    browser(reply(true), { mse: (type) => hevc(type) || type === hlsP5 });
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
  });

  it("vetoes Dolby Vision without suppressing HDR10 when LG reports false", async () => {
    browser(reply(false), { file: (type) => hevc(type) || type === p5, mse: hevc, decodes: async () => ({ supported: true, smooth: true }) });
    expect(await ranges()).toEqual(["SDR", "HDR10", "HDR10_PLUS", "HLG"]);
  });

  it.each([
    ["denied", reply(false, false)],
    ["missing flag", reply(undefined)],
    ["non-boolean flag", reply("false")],
    ["malformed JSON", "{"],
  ])("retains generic MIME detection for a %s reply", async (_, response) => {
    const request = browser(response, { file: (type) => hevc(type) || type === p5, mse: hevc });
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
    expect(request.cancel).toHaveBeenCalledTimes(1);
    expect(request.bridge?.onservicecallback).toBeNull();
  });

  it("retains generic detection without the bridge", async () => {
    const { call } = browser(undefined, { file: (type) => hevc(type) || type === p5, mse: hevc });
    vi.stubGlobal("window", { MediaSource: { isTypeSupported: hevc } });
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
    expect(call).not.toHaveBeenCalled();
  });

  it("does not query the bridge on other browsers", async () => {
    const { call } = browser(reply(false), { file: (type) => hevc(type) || type === p5, userAgent: LINUX });
    expect(await ranges()).toEqual(["SDR", "DOVI"]);
    expect(call).not.toHaveBeenCalled();
  });

  it("cancels a timed-out request and ignores a late reply", async () => {
    vi.useFakeTimers();
    const request = browser(undefined, { file: (type) => hevc(type) || type === p5, mse: hevc });
    const { clientCapabilities } = await import("$codecs");
    const result = clientCapabilities();
    const callback = request.bridge?.onservicecallback;
    expect(callback).toBeTypeOf("function");
    await vi.advanceTimersByTimeAsync(300);
    expect(request.cancel).toHaveBeenCalledTimes(1);
    expect(request.bridge?.onservicecallback).toBeNull();
    callback?.(reply(false));
    expect((await result).videoCodecs.find((v) => v.codec === "H265")?.videoRanges).toEqual(["SDR", "DOVI"]);
    expect(vi.getTimerCount()).toBe(0);
  });
});
