// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, describe, expect, it, vi } from "vitest";
import { registerTizenKeys, type Tizen } from "./tizen.js";

function setTizen(tizen: Tizen) {
  vi.stubGlobal("window", { tizen });
}

afterEach(() => { vi.unstubAllGlobals(); });

describe("registerTizenKeys", () => {
  it("batches just the optional app keys available on a partial Smart Remote", () => {
    const registerKeyBatch = vi.fn();
    const registerKey = vi.fn();
    setTizen({ tvinputdevice: {
      getSupportedKeys: () => ["MediaPlayPause", "Info", "ColorF0Red", "Exit"].map((name) => ({ name })),
      registerKeyBatch,
      registerKey,
    } });

    registerTizenKeys();

    expect(registerKeyBatch).toHaveBeenCalledExactlyOnceWith(["MediaPlayPause", "Info"], null, expect.any(Function));
    expect(registerKey).not.toHaveBeenCalled();
  });

  it("registers the remaining keys if the TV refuses one", () => {
    const registerKey = vi.fn((name: string) => {
      if (name === "Info") throw new Error("Not supported");
    });
    setTizen({ tvinputdevice: {
      getSupportedKeys: () => ["MediaPlay", "Info", "MediaPause", "MediaFastForward", "MediaTrackNext", "MediaTrackPrevious"].map((name) => ({ name })),
      registerKey,
    } });

    registerTizenKeys();

    expect(registerKey.mock.calls.flat()).toEqual(["MediaPlay", "Info", "MediaPause", "MediaFastForward", "MediaTrackNext", "MediaTrackPrevious"]);
  });

  it("falls back to single-key calls when the batch is rejected asynchronously", async () => {
    const registerKey = vi.fn();
    setTizen({ tvinputdevice: {
      getSupportedKeys: () => [{ name: "MediaStop" }, { name: "MediaRewind" }],
      registerKeyBatch(_names, _success, error) { queueMicrotask(() => error?.()); },
      registerKey,
    } });

    registerTizenKeys();
    await Promise.resolve();

    expect(registerKey.mock.calls.flat()).toEqual(["MediaStop", "MediaRewind"]);
  });

  it("skips registration when discovery is denied or returns no app keys", () => {
    const registerKeyBatch = vi.fn();
    const registerKey = vi.fn();
    const getSupportedKeys = vi.fn(() => [{ name: "ColorF0Red" }]);
    getSupportedKeys.mockImplementationOnce(() => { throw new Error("SecurityError"); });
    setTizen({ tvinputdevice: { getSupportedKeys, registerKeyBatch, registerKey } });

    expect(registerTizenKeys).not.toThrow();
    registerTizenKeys();

    expect(registerKeyBatch).not.toHaveBeenCalled();
    expect(registerKey).not.toHaveBeenCalled();
  });
});
