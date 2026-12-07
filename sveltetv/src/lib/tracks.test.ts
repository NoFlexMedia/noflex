// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { NO_TRACK_PREFERENCES as noPrefs, preferredAudio, subtitleLabel } from "$tracks";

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

describe("subtitleLabel", () => {
  it("names the language and keeps the track's own title", () => {
    expect(subtitleLabel({ language: "fre", title: "VFF" }, 0)).toBe("French · VFF");
    expect(subtitleLabel({ language: "eng", title: "English" }, 1)).toBe("English");
    expect(subtitleLabel({ title: "Signs" }, 2)).toBe("Signs");
    expect(subtitleLabel({}, 3)).toBe("Track 4");
  });
});
