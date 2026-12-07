// SPDX-License-Identifier: AGPL-3.0-only

/** These may skip revalidation when playback or a card's menu needs them. Other reads follow their document's @cache policy. */
export const LOOKUPS: ReadonlySet<string> = new Set(["WorkDetail", "MediaFiles", "ChildPage"]);
