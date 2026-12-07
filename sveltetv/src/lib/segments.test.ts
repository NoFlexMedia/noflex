// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { offerAt, type Segment } from "$segments";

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
