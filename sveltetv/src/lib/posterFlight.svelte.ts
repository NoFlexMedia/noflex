// SPDX-License-Identifier: AGPL-3.0-only

import { activeElement, getRenderer, type ElementNode } from "svelte-tv-native";
import type { RouteLocation } from "svelte-tv-native/primitives/router";
import { ease, richMotion } from "$theme";

export const POSTER_FLIGHT = Symbol("poster flight");

export interface PosterAddress {
  route: string;
  work: string;
  // A work can be in several rails on the same page. The title has no card.
  card?: string;
}

interface Poster extends PosterAddress {
  node: ElementNode;
  owner?: ElementNode;
  readonly art: string | null | undefined;
  readonly src: string | undefined;
  picture: () => PosterImage | undefined;
  carry?: (image: PosterImage) => void;
}

export function uploadedPoster(src: string) {
  const renderer = getRenderer();
  if (!renderer || !("createTexture" in renderer)) return;
  // Node.src uses the same default ImageTexture cache key.
  const texture = renderer.createTexture("ImageTexture", { src });
  if (texture.state === "loaded") return texture;
}

type PosterTexture = NonNullable<ReturnType<typeof uploadedPoster>>;
export interface PosterImage { art: string; texture: PosterTexture }

interface Rect { x: number; y: number; w: number; h: number }
interface Picture extends PosterImage { rect: Rect }
interface Flight extends Picture { target: PosterAddress }
interface Landing extends Flight { to: Rect }

const TARGET_WAIT = { open: 120, back: 180 };
const TRAVEL = { duration: 460, easing: ease.out };
const RETURN_LIMIT = 16;
const close = (a: Rect, b: Rect) => Math.max(Math.abs(a.x - b.x), Math.abs(a.y - b.y), Math.abs(a.w - b.w), Math.abs(a.h - b.h)) < 2;
const matches = (a: PosterAddress, b: PosterAddress) => a.route === b.route && a.work === b.work && a.card === b.card;
// Only the title slot can take the source pixels without its own art.
const acceptsArt = (poster: PosterAddress, art: Poster["art"], source: string) => art === source || (!poster.card && !art);

// Compose the renderer's live transforms, not the unscaled absX/absY: the
// source card may still be pressed or lifting, or inside a moving rail.
function rectOf(node: ElementNode, root: ElementNode, unpainted = false): Rect | undefined {
  const rect = { x: 0, y: 0, w: node.width, h: node.height };
  if (!(rect.w > 0 && rect.h > 0)) return;
  for (let part: ElementNode | undefined = node; part; part = part.parent) {
    if (!part.rendered || part.destroyed || (!(unpainted && part === node) && (part.alpha ?? 1) < 0.9)) return;
    const { width: w, height: h } = part;
    if ((part.clipping || part === root) &&
      (rect.x < -2 || rect.y < -2 || rect.x + rect.w > w + 2 || rect.y + rect.h > h + 2)) return;
    if (part === root) return rect;
    const { x, y, scaleX = 1, scaleY = 1, mountX = 0, mountY = 0, pivotX = 0.5, pivotY = 0.5, rotation } = part.lng;
    if (rotation || x === undefined || y === undefined || scaleX <= 0 || scaleY <= 0) return;
    rect.x = x + rect.x * scaleX + ((1 - scaleX) * pivotX - mountX) * w;
    rect.y = y + rect.y * scaleY + ((1 - scaleY) * pivotY - mountY) * h;
    rect.w *= scaleX;
    rect.h *= scaleY;
  }
}

export class PosterFlight {
  root?: ElementNode;
  current = $state.raw<Landing>();
  #waiting = $state.raw<Flight>();
  #hidden = $state.raw<Poster>();

  get busy() { return !!(this.#waiting || this.current); }

  holds(poster: PosterAddress, art: Poster["art"]) {
    const flight = this.current ?? this.#waiting;
    return !!flight && matches(flight.target, poster) && acceptsArt(poster, art, flight.art);
  }
  #posters = new Set<Poster>();
  #returns = new Map<string, PosterAddress>();
  #opening?: { from: PosterAddress; picture: Picture };
  #pending?: { flight: Flight; opener?: PosterAddress };
  #overlay?: ElementNode;
  #animation?: ReturnType<ElementNode["animate"]>;
  #timeout?: ReturnType<typeof setTimeout>;
  #frame = 0;

  register(poster: Poster) {
    this.#posters.add(poster);
    return () => {
      this.#posters.delete(poster);
      if (this.#hidden === poster) this.cancel();
    };
  }

  hidden(node?: ElementNode) { return !!node && this.#hidden?.node === node; }

  blur(owner?: ElementNode) { if (owner && this.#hidden?.owner === owner) this.cancel(); }

  open({ route, work, card }: PosterAddress, owner: ElementNode | undefined, navigate: () => void) {
    const from = { route, work, card };
    const picture = owner && this.#picture(from, owner);
    // Only a navigation made by this activation can spend the source.
    this.#opening = picture ? { from, picture } : undefined;
    try { navigate(); } finally { this.#opening = undefined; }
  }

  beforeLeave(from: RouteLocation, to: RouteLocation) {
    this.#pending = undefined;
    if (!richMotion() || from.key === to.key) return;
    const opening = this.#opening;
    if (opening?.from.route === from.key && to.pathname === `/works/${opening.from.work}`) {
      this.#pending = { flight: { ...opening.picture, target: { route: to.key, work: opening.from.work } }, opener: opening.from };
      return;
    }
    const opener = this.#returns.get(from.key);
    if (!opener || opener.route !== to.key || from.pathname !== `/works/${opener.work}`) return;
    const picture = this.#picture({ route: from.key, work: opener.work });
    if (picture) this.#pending = { flight: { ...picture, target: opener } };
  }

  arrive(key: string) {
    const pending = this.#pending;
    this.#pending = undefined;
    this.cancel();
    if (!richMotion() || pending?.flight.target.route !== key) return;
    if (pending.opener) {
      this.#returns.set(key, pending.opener);
      if (this.#returns.size > RETURN_LIMIT) this.#returns.delete(this.#returns.keys().next().value!);
    }
    const flight = this.#waiting = pending.flight;
    const wait = flight.target.card ? TARGET_WAIT.back : TARGET_WAIT.open;
    const deadline = performance.now() + wait;
    let previous: Rect | undefined;
    this.#timeout = setTimeout(() => this.cancel(), wait);
    const find = () => {
      if (flight !== this.#waiting) return;
      if (!richMotion() || performance.now() >= deadline || flight.texture.state !== "loaded") { this.cancel(); return; }
      const poster = this.#find(flight.target);
      const rect = poster && (!poster.owner || activeElement() === poster.owner) && this.root && rectOf(poster.node, this.root, !!poster.carry);
      if (rect && poster && acceptsArt(poster, poster.art, flight.art) && Math.abs((rect.w / rect.h) / (flight.rect.w / flight.rect.h) - 1) < 0.08) {
        if (poster.carry || (previous && close(previous, rect) && poster.src && uploadedPoster(poster.src))) {
          // A title can land on the source pixels without a loaded image of its own.
          poster.carry?.({ art: flight.art, texture: flight.texture });
          this.#hidden = poster;
          this.current = { ...flight, to: rect };
          this.#waiting = undefined;
          clearTimeout(this.#timeout);
          this.#timeout = setTimeout(() => this.cancel(), TRAVEL.duration + 100);
          return;
        }
        previous = rect;
      } else previous = undefined;
      this.#frame = requestAnimationFrame(find);
    };
    this.#frame = requestAnimationFrame(find);
  }

  show(flight: Landing, node: ElementNode) {
    if (flight !== this.current || this.#overlay) return;
    if (flight.texture.state !== "loaded") { this.cancel(); return; }
    this.#overlay = node;
    const { x, y, w, h } = flight.to;
    // Keep the rounded quad and cover crop at a fixed size during the flight.
    this.#animation = node.animate({ x, y, scaleX: w / flight.rect.w, scaleY: h / flight.rect.h }, TRAVEL).start();
    void this.#animation.waitUntilStopped().then(() => { if (flight === this.current) this.cancel(); });
  }

  cancel() {
    this.#waiting = undefined;
    this.current = undefined;
    this.#hidden = undefined;
    this.#overlay = undefined;
    this.#animation?.stop();
    this.#animation = undefined;
    clearTimeout(this.#timeout);
    cancelAnimationFrame(this.#frame);
  }

  reset() {
    this.cancel();
    this.#pending = undefined;
    this.#returns.clear();
  }

  #find(address: PosterAddress, owner?: ElementNode) {
    let match: Poster | undefined;
    for (const poster of this.#posters) {
      if (!matches(poster, address) || (owner && poster.owner !== owner) || poster.node.destroyed) continue;
      if (match) return; // Ambiguous IDs aren't safe to hide on Back.
      match = poster;
    }
    return match;
  }

  #picture(address: PosterAddress, owner?: ElementNode): Picture | undefined {
    if (!richMotion() || !this.root) return;
    const flight = this.current;
    if (flight?.texture.state === "loaded" && this.#overlay && matches(flight.target, address)) {
      const rect = rectOf(this.#overlay, this.root);
      if (rect) return { rect, texture: flight.texture, art: flight.art };
    }
    const poster = this.#find(address, owner);
    if (!poster) return;
    const image = poster.picture();
    const rect = image && rectOf(poster.node, this.root);
    if (image && rect) return { ...image, rect };
  }
}
