// SPDX-License-Identifier: AGPL-3.0-only
// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";
import { configureHost, type DictationEvent } from "$lib/host.js";

let send: (event: DictationEvent) => void = () => {};
const fake = { live: true, start: vi.fn((_prompt: string, listener: (event: DictationEvent) => void) => { send = listener; }), stop: vi.fn(), cancel: vi.fn(() => send({ type: "end", error: null })), takeVoiceKeys: vi.fn() };
configureHost({ dictation: fake });
const { canDictate, claimVoiceKeys, dictation, joinDictated, listen } = await import("$lib/speech.svelte.js");

describe("dictation", () => {
  it("is offered where the host recognises speech", () => {
    expect(canDictate()).toBe(true);
  });

  it("writes what's said after what was typed", () => {
    expect(joinDictated("jazz ", "for a rainy day")).toBe("jazz for a rainy day");
    expect(joinDictated("", "for a rainy day")).toBe("for a rainy day");
    expect(joinDictated("jazz", "")).toBe("jazz");
  });

  it("hears words as they come, and the voice's level", () => {
    const me = Symbol("field");
    const heard: [string, boolean][] = [];
    const ended = vi.fn();
    listen(me, "Search", (text, final) => heard.push([text, final]), ended);
    expect(dictation.owner).toBe(me);
    send({ type: "level", level: 0.6 });
    expect(dictation.level).toBe(0.6);
    send({ type: "text", text: "blue", final: false });
    send({ type: "text", text: "blue train", final: true });
    send({ type: "end", error: null });
    expect(heard).toEqual([["blue", false], ["blue train", true]]);
    expect(ended).toHaveBeenCalledWith(null, false);
    expect(dictation.owner).toBeNull();
  });

  it("drops the phrase on Back, before the scene sees the key", () => {
    const me = Symbol("field");
    const heard = vi.fn();
    const ended = vi.fn();
    const scene = vi.fn();
    document.addEventListener("keydown", scene);
    listen(me, "Search", heard, ended);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "GoBack", bubbles: true }));
    expect(fake.cancel).toHaveBeenCalled();
    expect(scene).not.toHaveBeenCalled();
    expect(ended).toHaveBeenCalledWith(null, true);
    send({ type: "text", text: "late", final: true });
    expect(heard).not.toHaveBeenCalled();
    document.removeEventListener("keydown", scene);
  });

  it("starts from the remote's search key only while a field claims it", () => {
    const start = vi.fn();
    const scene = vi.fn();
    document.addEventListener("keydown", scene);
    const release = claimVoiceKeys(Symbol("field"), start);
    expect(fake.takeVoiceKeys).toHaveBeenLastCalledWith(true);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "BrowserSearch", bubbles: true }));
    expect(start).toHaveBeenCalledTimes(1);
    release();
    expect(fake.takeVoiceKeys).toHaveBeenLastCalledWith(false);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "BrowserSearch", bubbles: true }));
    expect(start).toHaveBeenCalledTimes(1);
    expect(scene).toHaveBeenCalledTimes(1);
    document.removeEventListener("keydown", scene);
  });
});
