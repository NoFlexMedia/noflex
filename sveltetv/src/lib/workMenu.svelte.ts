// SPDX-License-Identifier: AGPL-3.0-only

import type { Work } from "$lib/types.js";

export interface WorkMenuEntry { work: Work }

let opened = $state.raw<WorkMenuEntry | null>(null);

export function openWorkMenu(work: Work): void { opened = { work }; }
export function closeWorkMenu(): void { opened = null; }
export function openedWorkMenu(): WorkMenuEntry | null { return opened; }
