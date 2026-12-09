// SPDX-License-Identifier: AGPL-3.0-only

export interface Tizen {
  tvinputdevice?: {
    getSupportedKeys(): { name: string }[];
    registerKey(name: string): void;
    registerKeyBatch?(names: string[], success?: (() => void) | null, error?: () => void): void;
  };
  application?: {
    getCurrentApplication(): { exit(): void };
  };
}

const optionalKeys = new Set([
  "MediaPlay", "MediaPause", "MediaPlayPause", "MediaStop", "MediaFastForward", "MediaRewind", "MediaTrackNext", "MediaTrackPrevious", "Info",
]);

export function registerTizenKeys(): void {
  try {
    const input = window.tizen?.tvinputdevice;
    if (!input) return;
    const names = input.getSupportedKeys().map(({ name }) => name).filter((name) => optionalKeys.has(name));
    if (!names.length) return;

    const registerIndividually = () => {
      for (const name of names) {
        try { input.registerKey(name); } catch { /* don't lose the other keys */ }
      }
    };
    if (input.registerKeyBatch) {
      try {
        input.registerKeyBatch(names, null, registerIndividually);
        return;
      } catch { /* try each key */ }
    }
    registerIndividually();
  } catch { /* Back and the D-pad need no registration. */ }
}

export function exitTizen(): void {
  try { window.tizen?.application?.getCurrentApplication().exit(); } catch { /* unavailable */ }
}
