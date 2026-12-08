// SPDX-License-Identifier: AGPL-3.0-only
// @vitest-environment jsdom
//
// A chip's inset is the same on both sides whatever it says: its width is the
// label's as the renderer measures it. Glyphs here are deliberately uneven,
// so a width estimated from the label's length can't pass.

import type { Component } from "svelte";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { Config, createRenderer, type ElementNode } from "svelte-tv-native";
import Badge from "$components/Badge.svelte";
import Chip from "$components/Chip.svelte";
import StatusChip from "$components/StatusChip.svelte";
import { badge, chip } from "$theme";

const NARROW = new Set("iljtf.,:;!'| ");
const WIDE = new Set("QWMmwOGD%");
/** Pixels at 20px: what a real face's mixed widths look like to a layout. */
const measure = (text: string, fontSize: number) =>
  [...text].reduce((sum, char) => sum + (NARROW.has(char) ? 6 : WIDE.has(char) ? 17 : 11), 0) * (fontSize / 20);

const settle = async () => { for (let i = 0; i < 6; i++) await new Promise((resolve) => setTimeout(resolve, 0)); };

let scene: ReturnType<typeof createRenderer> | undefined;
let container: HTMLElement;
const original = HTMLElement.prototype.getBoundingClientRect;

beforeEach(() => {
  Config.domRendererEnabled = true;
  Config.animationsEnabled = false;
  // Fonts count as loaded, so text measures at once rather than after a fallback delay.
  Object.defineProperty(document, "fonts", { value: { status: "loaded" }, configurable: true });
  container = document.createElement("div");
  document.body.append(container);
  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    // The DOM renderer sets innerText, which jsdom keeps as a plain property.
    const text = (this as HTMLElement & { innerText?: string }).innerText || this.textContent || "";
    const leaf = this.childElementCount === 0 && !!text;
    const fontSize = parseFloat(this.style.fontSize) || 20;
    const cap = parseFloat(this.style.maxWidth) || Infinity;
    const width = leaf ? Math.min(cap, measure(text, fontSize)) : 0;
    const height = leaf ? parseFloat(this.style.lineHeight) || fontSize : 0;
    return { x: 0, y: 0, top: 0, left: 0, width, height, right: width, bottom: height, toJSON: () => ({}) } as DOMRect;
  };
});

afterEach(() => {
  scene?.destroy();
  scene = undefined;
  container.remove();
  HTMLElement.prototype.getBoundingClientRect = original;
  Reflect.deleteProperty(document, "fonts");
  Config.domRendererEnabled = false;
});

async function mount<Props extends Record<string, any>>(component: Component<Props>, props: Props): Promise<ElementNode> {
  scene = createRenderer({ appWidth: 2133, appHeight: 1200 }, container);
  scene.render(component as unknown as Parameters<typeof scene.render>[0], props);
  await settle();
  const node = scene.rootNode.children[0] as ElementNode;
  expect(node).toBeDefined();
  return node;
}

/** Edge to first child, and last child to edge, of a laid-out row. */
function insets(row: ElementNode) {
  const items = (row.children as ElementNode[]).filter((child) => child.flexItem !== false);
  const first = items[0]!;
  const last = items[items.length - 1]!;
  return { left: first.x ?? 0, right: (row.width ?? 0) - ((last.x ?? 0) + (last.width ?? 0)), items };
}

describe("Chip", () => {
  const labels = ["Queued", "Pending approval", "Waiting for release", "W", "Downloading 40%"];
  for (const size of ["compact", "regular"] as const) {
    for (const label of labels) {
      for (const icon of [undefined, "queue"]) {
        it(`${size} "${label}"${icon ? " with an icon" : ""}`, async () => {
          const row = await mount(Chip, { label, size, icon });
          const { left, right, items } = insets(row);
          const m = chip[size];
          expect(items.length).toBe(icon ? 2 : 1);
          expect(Math.abs(left - right)).toBeLessThanOrEqual(1);
          expect(left).toBeCloseTo(m.insetX, 0);
          expect(row.height).toBe(m.line + 2 * m.insetY);
          const text = items[items.length - 1]!;
          expect(text.width).toBeCloseTo(measure(label, m.font), 0);
        });
      }
    }
    it(`${size} with a meter keeps its inset`, async () => {
      const row = await mount(StatusChip, { request: { status: "DOWNLOADING", progress: 0.4 }, size });
      const { left, right } = insets(row);
      expect(Math.abs(left - right)).toBeLessThanOrEqual(1);
      expect(left).toBeCloseTo(chip[size].insetX, 0);
    });
    // The WebGL renderer lays a text with a maxWidth out at that width, so a
    // label that fits must carry none, or the chip stretches to its maximum.
    it(`${size} with room to spare takes no maximum`, async () => {
      const row = await mount(Chip, { label: "Queued", size, icon: "queue", maxWidth: 400 });
      const { items } = insets(row);
      expect(items[1]!.maxWidth || 0).toBe(0);
      expect(row.width).toBeLessThan(400);
    });
    it(`${size} cut short at its maximum keeps its inset`, async () => {
      const row = await mount(Chip, { label: "A label far too long for the room it has on a card", size, icon: "tag", maxWidth: 240 });
      const m = chip[size];
      const { items } = insets(row);
      expect(items[1]!.maxWidth).toBe(240 - 2 * m.insetX - m.icon - m.gap);
    });
  }
});

describe("Badge", () => {
  it.each([3, 42, 1000])("%i is at least as wide as it's tall, with even sides", async (count) => {
    const row = await mount(Badge, { count });
    const { left, right } = insets(row);
    expect(row.width).toBeGreaterThanOrEqual(row.height ?? 0);
    expect(Math.abs(left - right)).toBeLessThanOrEqual(1);
    expect(row.height).toBe(badge.line + 2 * badge.insetY);
  });
});
