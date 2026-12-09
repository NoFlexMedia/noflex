// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { endsAt } from "$format";
import { ago } from "$lib/format.js";

describe("ago", () => {
  const now = Date.parse("2026-12-07T12:00:00Z");
  const before = (seconds: number) => new Date(now - seconds * 1000).toISOString();

  it("says how long ago, in words", () => {
    expect(ago(before(10), now)).toBe("just now");
    expect(ago(before(70), now)).toBe("a minute ago");
    expect(ago(before(5 * 60), now)).toBe("5 minutes ago");
    expect(ago(before(3600), now)).toBe("an hour ago");
    expect(ago(before(86_400), now)).toBe("yesterday");
    expect(ago(before(3 * 86_400), now)).toBe("3 days ago");
    expect(ago(before(8 * 86_400), now)).toBe("last week");
  });

  it("says nothing for what it can't read", () => {
    expect(ago(null, now)).toBe("");
    expect(ago("soon", now)).toBe("");
  });
});

describe("endsAt", () => {
  const now = new Date(2026, 11, 8, 19, 33).getTime();
  const twoHours = 2 * 60 * 60 * 1000;

  it("says when what's left ends, played from now", () => {
    expect(endsAt(twoHours, now, 1, false)).toBe("Ends at 21:33");
  });

  it("ends sooner played faster, and reads a speed of zero as normal", () => {
    expect(endsAt(twoHours, now, 2, false)).toBe("Ends at 20:33");
    expect(endsAt(twoHours, now, 0, false)).toBe("Ends at 21:33");
  });

  it("says nothing when nothing is left", () => {
    expect(endsAt(0, now)).toBe("");
    expect(endsAt(-5000, now)).toBe("");
    expect(endsAt(null, now)).toBe("");
  });
});
