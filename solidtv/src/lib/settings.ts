// SPDX-License-Identifier: AGPL-3.0-only
//
// What belongs to this TV rather than the viewer: how captions read across this room,
// and how its remote behaves. What follows the viewer between devices is their
// `playbackPreferences` on the server (`savePlaybackPrefs`).

import type { SubtitlePlace } from "$player";
import { host } from "$lib/host.js";
import { reactive } from "$lib/state.js";

const KEY = "noflex.settings";

const DEFAULTS = {
  captionSize: "medium" as "small" | "medium" | "large",
  captionBackground: "dim" as "none" | "dim" | "solid",
  captionPlace: "below" as SubtitlePlace,
  /** Seconds the skip buttons and a press of Left or Right move. */
  skipStep: 10,
  /** Whether recaps and intros skip themselves. Credits always ask. */
  autoSkip: false,
  /** The title's art, blurred, in the bars a picture leaves; off leaves them black. */
  playerBackdrop: true,
  /** Seconds the next episode waits, from when the credits start. */
  upNextSeconds: 10,
  allowHdr: true,
  /** Whether a card's menu has been opened here, after which nothing says how. */
  cardMenuKnown: false,
  /** The player's quality choice, as `encodeChoice` keeps it: `original`, `auto` or a step's bitrate; "" until one is picked here. */
  quality: "",
};

export type DeviceSettings = typeof DEFAULTS;

function stored(): Partial<DeviceSettings> {
  try {
    return JSON.parse(host.storage.get(KEY) ?? "{}") as Partial<DeviceSettings>;
  } catch {
    return {};
  }
}

export const settings = reactive<DeviceSettings>({ ...DEFAULTS, ...stored() });

export function changeSetting<K extends keyof DeviceSettings>(key: K, value: DeviceSettings[K]): void {
  settings[key] = value;
  host.storage.set(KEY, JSON.stringify(settings));
}

/** The steps a skip can take, as on the web and the apps. */
export const SKIP_STEPS = [5, 10, 15, 30] as const;

export const CAPTION_SIZES: Record<DeviceSettings["captionSize"], number> = { small: 36, medium: 44, large: 60 };
export const CAPTION_BACKGROUNDS: Record<DeviceSettings["captionBackground"], number> = { none: 0x00000000, dim: 0x000000b3, solid: 0x000000ff };

