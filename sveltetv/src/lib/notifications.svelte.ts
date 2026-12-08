// SPDX-License-Identifier: AGPL-3.0-only
//
// The notifications panel the sidebar's bell opens. The unread count is
// pushed (`requests.svelte.ts`); the list is read when the panel opens.

export const notificationsSheet = $state({ open: false });

export function openNotifications(): void { notificationsSheet.open = true; }
export function closeNotifications(): void { notificationsSheet.open = false; }

/** Where a notification leads on the TV: the title once it plays, else what it's about. */
export function notificationPath(note: { kind: string; workId?: string | null; requestId?: string | null; reportId?: string | null }): string | null {
  if (note.workId && (note.kind === "REQUEST_AVAILABLE" || note.kind === "REQUEST_PARTIALLY_AVAILABLE")) return `/works/${note.workId}`;
  if (note.kind === "WATCHLIST_NOT_REQUESTED") return "/watchlist";
  if (note.requestId) return "/requests";
  // Reports are worked through in a browser or the app; the title is what the TV can show.
  return note.workId ? `/works/${note.workId}` : null;
}
