// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { capturedLine, capturedSubtitles, reportHeading } from "$lib/reports.svelte.js";

describe("capturedLine", () => {
  it("says where the viewer was and how it played, in one line", () => {
    expect(capturedLine({ positionMs: 3_733_000, audio: "English 5.1", subtitles: "English", plan: "TRANSCODE_VIDEO" }, ["Remux 2160p", null]))
      .toBe("At 1:02:13 · English 5.1 · English subtitles · Video transcoded · Remux 2160p");
  });

  it("keeps a subtitle name that already says so, and leaves out what wasn't captured", () => {
    expect(capturedLine({ subtitles: "Subtitles off" })).toBe("Subtitles off");
    expect(capturedLine(null, ["NoFlex for Android TV"])).toBe("NoFlex for Android TV");
    expect(capturedLine(undefined)).toBe("");
  });
});

describe("reportHeading", () => {
  it("names an episode with its series and place, and a film with its year", () => {
    expect(reportHeading({ id: "e", kind: "EPISODE", title: "Pilot", seriesTitle: "Breaking Bad", indexNumber: 1, parentIndex: 1 })).toBe("Breaking Bad · S1 · E1 · Pilot");
    expect(reportHeading({ id: "m", kind: "MOVIE", title: "Heat", year: 1995 })).toBe("Heat (1995)");
    expect(reportHeading(null)).toBe("");
  });
});

describe("capturedSubtitles", () => {
  const choices = [{ value: "off", label: "Off" }, { value: "2", label: "English (SDH)" }];

  it("captures the shown track by name, and nothing showing as null, as the other clients send", () => {
    expect(capturedSubtitles(2, choices)).toBe("English (SDH)");
    expect(capturedSubtitles(null, choices)).toBeNull();
    expect(capturedSubtitles(undefined, choices)).toBeNull();
    expect(capturedSubtitles(7, choices)).toBeNull();
  });
});
