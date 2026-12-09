// SPDX-License-Identifier: AGPL-3.0-only
//
// Music and audiobooks never play over each other: whichever starts pauses
// the other, and only the one playing answers the lock screen's keys. Each
// registers how it pauses and how it takes the Media Session.

interface Holder { pause: () => void; claim: () => void }

const holders = new Map<string, Holder>();

export function registerAudio(owner: string, holder: Holder): void {
  holders.set(owner, holder);
}

/** `owner` is about to play: pause everyone else and give it the Media Session. */
export function takeAudio(owner: string): void {
  for (const [name, holder] of holders) if (name !== owner) holder.pause();
  holders.get(owner)?.claim();
}
