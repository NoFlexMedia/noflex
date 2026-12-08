// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { DEFAULT_SKIP, offerAt, skipAction, type Segment } from "$segments";

const MINUTE = 60_000;
const film: Segment[] = [
  { kind: "INTRO", startMs: 0, endMs: MINUTE },
  { kind: "CREDITS", startMs: 100 * MINUTE, endMs: 102 * MINUTE },
  // A mid-credits scene, then the rest of the credits, then a scene and logos.
  { kind: "CREDITS", startMs: 104 * MINUTE, endMs: 110 * MINUTE },
];

describe("offerAt", () => {
  it("offers to skip the segment playing, until its last moments", () => {
    expect(offerAt(film, 30_000, 115 * MINUTE, true)).toMatchObject({ kind: "skip", label: "Skip intro", segment: film[0] });
    expect(offerAt(film, MINUTE - 1000, 115 * MINUTE, true)).toBeNull();
    expect(offerAt(film, 2 * MINUTE, 115 * MINUTE, true)).toBeNull();
  });

  it("skips credits to the scene that follows them, even with an episode next", () => {
    expect(offerAt(film, 101 * MINUTE, 115 * MINUTE, true)).toMatchObject({ kind: "skip", segment: film[1] });
    expect(offerAt(film, 105 * MINUTE, 115 * MINUTE, true)).toMatchObject({ kind: "skip", segment: film[2] });
  });

  it("leads credits that run to the end to the next episode, or offers nothing", () => {
    const episode: Segment[] = [{ kind: "CREDITS", startMs: 40 * MINUTE, endMs: 42 * MINUTE - 2000 }];
    const near = 42 * MINUTE - 2500;
    expect(offerAt(episode, 41 * MINUTE, 42 * MINUTE, true)).toEqual({ kind: "next", segment: episode[0] });
    // Up Next stays up through the credits' last moments, unlike a skip button.
    expect(offerAt(episode, near, 42 * MINUTE, true)).toEqual({ kind: "next", segment: episode[0] });
    expect(offerAt(episode, 41 * MINUTE, 42 * MINUTE, false)).toBeNull();
  });
});

describe("skipAction", () => {
  const intro = offerAt(film, 30_000, 115 * MINUTE, true);

  it("follows the viewer's mode for the segment's kind", () => {
    expect(skipAction(intro, DEFAULT_SKIP)).toBe("ask");
    expect(skipAction(intro, { ...DEFAULT_SKIP, intro: "AUTO" })).toBe("auto");
    expect(skipAction(intro, { ...DEFAULT_SKIP, intro: "NEVER" })).toBeNull();
    expect(skipAction(intro, { ...DEFAULT_SKIP, credits: "NEVER" })).toBe("ask");
  });

  it("skips by itself once a playthrough, then offers the button", () => {
    expect(skipAction(intro, { ...DEFAULT_SKIP, intro: "AUTO" }, () => true)).toBe("ask");
  });

  it("leaves Up Next to the credits that run to the end", () => {
    const episode: Segment[] = [{ kind: "CREDITS", startMs: 40 * MINUTE, endMs: 42 * MINUTE }];
    expect(skipAction(offerAt(episode, 41 * MINUTE, 42 * MINUTE, true), { ...DEFAULT_SKIP, credits: "NEVER" })).toBe("ask");
  });

  it("offers nothing without an offer, and every button to a viewer who set nothing", () => {
    expect(skipAction(null, { ...DEFAULT_SKIP, intro: "AUTO" })).toBeNull();
    expect(skipAction(intro, null)).toBe("ask");
    expect(skipAction(intro, undefined)).toBe("ask");
  });

  it("reads each kind's own mode", () => {
    const episode: Segment[] = [
      { kind: "RECAP", startMs: 0, endMs: MINUTE },
      { kind: "INTRO", startMs: MINUTE, endMs: 2 * MINUTE },
      { kind: "CREDITS", startMs: 40 * MINUTE, endMs: 41 * MINUTE },
      { kind: "PREVIEW", startMs: 42 * MINUTE, endMs: 43 * MINUTE },
    ];
    const at = (ms: number) => offerAt(episode, ms, 50 * MINUTE, true);
    const skip = { recap: "AUTO", intro: "NEVER", credits: "AUTO", preview: "NEVER" } as const;
    expect(skipAction(at(30_000), skip)).toBe("auto");
    expect(skipAction(at(90_000), skip)).toBeNull();
    // Credits a scene follows skip like any other part.
    expect(skipAction(at(40.5 * MINUTE), skip)).toBe("auto");
    expect(skipAction(at(42.5 * MINUTE), skip)).toBeNull();
  });

  it("asks again for a part sought back into after it skipped itself", () => {
    const skipped = new Set<number>();
    const skip = { ...DEFAULT_SKIP, intro: "AUTO" } as const;
    const seen = (segment: Segment) => skipped.has(segment.startMs);
    expect(skipAction(intro, skip, seen)).toBe("auto");
    skipped.add(intro!.segment.startMs);
    expect(skipAction(offerAt(film, 10_000, 115 * MINUTE, true), skip, seen)).toBe("ask");
  });
});
