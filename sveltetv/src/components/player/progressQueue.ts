// SPDX-License-Identifier: AGPL-3.0-only

/** Send progress in order even when the player has already left the scene. */
export function progressQueue(isCurrent: () => boolean) {
  let tail = Promise.resolve();
  return function enqueue<T>(send: () => Promise<T>, apply?: (result: T) => void): Promise<void> {
    return tail = tail.then(async () => {
      if (!isCurrent()) return;
      try {
        const result = await send();
        if (isCurrent()) apply?.(result);
      } catch { /* best effort */ }
    });
  };
}
