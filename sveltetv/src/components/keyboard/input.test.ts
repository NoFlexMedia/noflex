// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it, vi } from "vitest";
import { shortcutsFor, textKeys } from "./input.js";

describe("keyboard shortcuts", () => {
  it("offers schemes and the local prefix for an empty address, then only the IP prefix", () => {
    expect(shortcutsFor("url", "")).toEqual(["https://", "http://", "192.168."]);
    expect(shortcutsFor("url", "https://")).toEqual(["192.168."]);
    expect(shortcutsFor("url", "HTTP://")).toEqual(["192.168."]);
  });

  it("offers endings while typing a hostname and keeps the empty row after completion", () => {
    expect(shortcutsFor("url", "nas")).toEqual([".com", ".net", ".org", ".local"]);
    expect(shortcutsFor("url", "https://nas.loca")).toContain(".local");
    for (const address of ["https://nas.LOCAL", "http://192.168.", "nas.local:28794", "noflex.example/noflex"]) {
      expect(shortcutsFor("url", address)).toEqual([]);
    }
  });

  it("never offers or reserves shortcuts for general or password input, even for a URL-like value", () => {
    for (const value of ["", "https://", "nas", "http://192.168."]) {
      expect(shortcutsFor("password", value)).toBeUndefined();
      expect(shortcutsFor("text", value)).toBeUndefined();
    }
  });
});

describe("physical entry", () => {
  it("submits only on physical Enter after typing and gives it back to OK after navigation", () => {
    const insert = vi.fn();
    const submit = vi.fn();
    const key = textKeys({ accepts: () => true, insert, erase: () => false, submit });
    const press = (keyName: string, code = "", repeat = false) => key({ key: keyName, code, repeat } as KeyboardEvent);
    expect(press("Enter", "Enter")).toBeFalsy();
    expect(press("a", "KeyA")).toBe(true);
    expect(insert).toHaveBeenCalledWith("a");
    expect(press("Enter")).toBeFalsy();
    expect(submit).not.toHaveBeenCalled();
    expect(press("Enter", "Enter")).toBe(true);
    expect(press("Enter", "Enter", true)).toBe(true);
    expect(submit).toHaveBeenCalledOnce();
    expect(press("Enter", "NumpadEnter")).toBe(true);
    expect(submit).toHaveBeenCalledTimes(2);
    expect(press("ArrowRight")).toBeFalsy();
    expect(press("Enter", "Enter")).toBeFalsy();
  });

  it("consumes physical Enter for a short PIN even when unlock does not run", () => {
    let pin = "";
    const unlock = vi.fn();
    const key = textKeys({
      accepts: (digit) => digit >= "0" && digit <= "9",
      insert: (digit) => { pin += digit; },
      erase: () => false,
      submit: () => { if (pin.length >= 4) unlock(); },
    });
    expect(key({ key: "1", code: "Digit1" } as KeyboardEvent)).toBe(true);
    expect(key({ key: "Enter", code: "Enter" } as KeyboardEvent)).toBe(true);
    expect(unlock).not.toHaveBeenCalled();
  });

  it("leaves Enter to OK when the flow has no submit callback", () => {
    const key = textKeys({ accepts: () => true, insert: vi.fn(), erase: () => false });
    expect(key({ key: "a", code: "KeyA" } as KeyboardEvent)).toBe(true);
    expect(key({ key: "Enter", code: "Enter" } as KeyboardEvent)).toBeFalsy();
  });

  it("edits with Delete and physical Backspace but leaves remote Back alone", () => {
    const erase = vi.fn(() => true);
    const key = textKeys({ accepts: () => true, insert: vi.fn(), erase });
    const press = (keyName: string, code = "") => key({ key: keyName, code } as KeyboardEvent);
    expect(press("Escape")).toBeFalsy();
    expect(press("Backspace")).toBeFalsy();
    expect(erase).not.toHaveBeenCalled();
    expect(press("Backspace", "Backspace")).toBe(true);
    expect(press("Delete", "Delete")).toBe(true);
    erase.mockReturnValue(false);
    expect(press("Backspace", "Backspace")).toBeFalsy();
  });
});
