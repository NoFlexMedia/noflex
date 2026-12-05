// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import type { ElementNode } from "@solidtv/solid";
import { arrive, claim, leaveBack, noteFocus, returning, settle, sought } from "$lib/focus.js";

const node = (props: Record<string, unknown>, parent?: ElementNode) => ({ ...props, parent, children: [] }) as unknown as ElementNode;
const notKept = () => false;

describe("places", () => {
  it("finds a page's place on Back, and only on Back", () => {
    arrive("/libraries/a", false);
    noteFocus(node({ place: "grid:7" }));
    arrive("/works/x", false);
    expect(returning()).toBe(false);
    leaveBack(notKept);
    arrive("/libraries/a", true);
    expect(sought()).toBe("grid:7");
    expect(claim("work:")).toBeUndefined();
    expect(claim("grid:")).toBe("grid:7");
    expect(returning()).toBe(false);

    arrive("/works/x", false);
    arrive("/libraries/a", false);
    expect(returning()).toBe(false);
  });

  it("names the place by the nearest element that has one, and forgets it on one that doesn't", () => {
    arrive("/collections", false);
    const rail = node({ place: "rail" });
    noteFocus(node({}, rail));
    arrive("/works/y", false);
    leaveBack(notKept);
    expect(sought()).toBe("rail");
    settle();

    arrive("/works/z", false);
    noteFocus(node({ place: "work:e1" }));
    noteFocus(node({}));
    arrive("/works/e1", false);
    leaveBack(notKept);
    expect(sought()).toBeUndefined();
  });

  it("keeps the place under a sheet over the page", () => {
    arrive("/account", false);
    noteFocus(node({ place: "mark:1" }));
    noteFocus(node({}, node({ aside: true })));
    arrive("/works/m", false);
    leaveBack(notKept);
    expect(sought()).toBe("mark:1");
    settle();
  });

  it("follows Search's text without counting it as another page", () => {
    arrive("/works/q", false);
    arrive("/search?text=a", false);
    arrive("/search?text=ab", false);
    noteFocus(node({ place: "grid:2" }));
    arrive("/works/r", false);
    leaveBack(notKept);
    expect(sought()).toBe("grid:2");
    arrive("/search?text=ab", true);
    settle();
    leaveBack(notKept);
    expect(sought()).toBeUndefined();
  });

  it("leaves a kept-alive page's focus alone", () => {
    arrive("/", false);
    noteFocus(node({ place: "work:h" }));
    arrive("/works/h", false);
    leaveBack((path) => path === "/");
    expect(sought()).toBeUndefined();
  });
});
