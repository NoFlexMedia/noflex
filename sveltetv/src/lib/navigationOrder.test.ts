// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { arrange, arranged, DEFAULT_ORDER, moved } from "$lib/navigationOrder.js";

describe("arrange", () => {
  it("is the default order for a viewer who arranged nothing", () => {
    expect(arrange([])).toEqual(DEFAULT_ORDER);
  });

  it("keeps Home first, drops unknown ids and repeats", () => {
    const order = arrange(["search", "home", "nope", "search", "discover"]);
    expect(order[0]).toBe("home");
    expect(order[1]).toBe("search");
    expect(order).not.toContain("nope");
    expect(order.filter((id) => id === "search")).toHaveLength(1);
  });

  it("puts a destination the saved order lacks after the one it follows by default", () => {
    const saved = arrange([]).filter((id) => id !== "discover");
    const order = arrange(["watch-together", ...saved.filter((id) => id !== "watch-together")]);
    expect(order.indexOf("discover")).toBe(order.indexOf("category:PHOTOS") + 1);
    expect(order[1]).toBe("watch-together");
  });
});

describe("moved", () => {
  // A TV draws no Photos or Watch together destination.
  const shown = ["home", "search", "category:MOVIES", "discover", "collections"];

  it("steps past the neighbour the client draws, leaving the rest in place", () => {
    const order = moved([], shown, "collections", -1)!;
    expect(order.indexOf("collections")).toBeLessThan(order.indexOf("discover"));
    // Photos stays where the web put it, between Discover and Collections by default.
    expect(order.indexOf("photos")).toBeGreaterThan(order.indexOf("discover"));
    const down = moved([], shown, "discover", 1)!;
    expect(down.indexOf("discover")).toBe(down.indexOf("collections") + 1);
  });

  it("never moves Home, or anything above it or past the end", () => {
    expect(moved([], shown, "home", 1)).toBeNull();
    expect(moved([], shown, "search", -1)).toBeNull();
    expect(moved([], shown, "collections", 1)).toBeNull();
    expect(moved([], shown, "photos", 1)).toBeNull();
  });
});

describe("arranged", () => {
  it("tells a viewer's own arrangement from the default", () => {
    expect(arranged([], [])).toBe(false);
    expect(arranged(DEFAULT_ORDER, ["home"])).toBe(false);
    expect(arranged([], ["discover"])).toBe(true);
    expect(arranged(moved([], DEFAULT_ORDER, "watch-together", -1)!, [])).toBe(true);
  });
});
