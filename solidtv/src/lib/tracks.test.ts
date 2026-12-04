// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { noPrefs, preferredAudio } from "$lib/tracks.js";

// A French release with the original English beside it: the dub is flagged default.
const dubbed = [{ language: "fre", default: true }, { language: "eng", default: false }];

describe("preferredAudio", () => {
  it("falls back to the device's language, whatever its region", () => {
    expect(preferredAudio(dubbed, noPrefs, ["en-US", "en"])).toBe(1);
  });

  it("puts the viewer's own languages ahead of the device's", () => {
    expect(preferredAudio(dubbed, { ...noPrefs, audioLanguages: ["fr"] }, ["en-GB"])).toBe(0);
  });

  it("plays the file's default when nobody speaks what it has", () => {
    expect(preferredAudio(dubbed, { ...noPrefs, audioLanguages: ["ja"] }, ["de-DE"])).toBe(0);
  });
});
