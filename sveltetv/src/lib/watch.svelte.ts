// SPDX-License-Identifier: AGPL-3.0-only
//
// Progress and favorites as they change here, so cards update without refetching:
// lists fetched with `request` aren't redrawn by graphcache.

import { SvelteMap } from "svelte/reactivity";
import type { UserData, Work } from "$lib/types.js";

const overrides = new SvelteMap<string, UserData>();

export function setUserData(id: string, data: UserData): void { overrides.set(id, data); }

/** What's known of a work's play state; reactive. */
export function userDataOf(work: Pick<Work, "id" | "userData">): UserData | null {
  return overrides.get(work.id) ?? work.userData ?? null;
}

export function resetWatch(): void { overrides.clear(); }
