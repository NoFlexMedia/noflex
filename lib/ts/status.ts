// SPDX-License-Identifier: AGPL-3.0-only
//
// How a request's or a problem report's status reads as a chip, for every
// client: a short label for compact chips on cards and in lists, the full one
// for regular chips on title pages and in sheets, a tone and a Phosphor icon.
// `flutter/lib/utils/status_chip.dart` ports it; `lib/status-cases.json` holds
// the cases both are tested against.

/** A chip's colour, from the shared tokens (DESIGN.md, Chips and badges). */
export type ChipTone = "neutral" | "progress" | "success" | "warning" | "danger";

export interface StatusChip {
  /** For compact chips: on cards and in lists. */
  short: string;
  /** For regular chips, and for assistive tech wherever a short one shows. */
  label: string;
  tone: ChipTone;
  /** A Phosphor icon's name, in its kebab case (`check-circle`). */
  icon: string;
  /** How far a download is, 0–1, for the meter along the chip's foot. */
  progress: number | null;
}

type Entry = Omit<StatusChip, "progress">;

const REQUEST: Record<string, Entry> = {
  PENDING: { short: "Pending", label: "Pending approval", tone: "warning", icon: "hourglass" },
  APPROVED: { short: "Approved", label: "Approved", tone: "progress", icon: "check" },
  // Handed to the service, which looks when it's due: to the viewer, it's being looked for.
  SUBMITTED: { short: "Searching", label: "Searching", tone: "progress", icon: "magnifying-glass" },
  SEARCHING: { short: "Searching", label: "Searching", tone: "progress", icon: "magnifying-glass" },
  AWAITING_RELEASE: { short: "Unreleased", label: "Waiting for release", tone: "warning", icon: "calendar-blank" },
  QUEUED: { short: "Queued", label: "Queued", tone: "progress", icon: "queue" },
  DOWNLOADING: { short: "Downloading", label: "Downloading", tone: "progress", icon: "download-simple" },
  IMPORTING: { short: "Importing", label: "Importing", tone: "progress", icon: "tray-arrow-down" },
  PARTIALLY_AVAILABLE: { short: "Partly available", label: "Partly available", tone: "success", icon: "circle-half" },
  AVAILABLE: { short: "Available", label: "Available", tone: "success", icon: "check-circle" },
  FAILED: { short: "Failed", label: "Failed", tone: "danger", icon: "warning-circle" },
  REJECTED: { short: "Rejected", label: "Rejected", tone: "danger", icon: "prohibit" },
  CANCELLED: { short: "Cancelled", label: "Cancelled", tone: "neutral", icon: "x-circle" },
};

const REPORT: Record<string, Entry> = {
  OPEN: { short: "Open", label: "Open", tone: "warning", icon: "flag" },
  RESOLVED: { short: "Resolved", label: "Resolved", tone: "success", icon: "check-circle" },
};

/** Every request status there is. */
export const REQUEST_STATUSES = Object.keys(REQUEST);

const unknown = (status: string): Entry => ({ short: status, label: status, tone: "neutral", icon: "circle-dashed" });

/**
 * A request's chip. A download with progress reads "Downloading 40%", and
 * "40%" beside its icon and meter where it's compact, so a narrow card
 * cuts nothing that moves; never 100% until it is.
 */
export function requestChip(req: { status: string; progress?: number | null }): StatusChip {
  const entry = REQUEST[req.status] ?? unknown(req.status);
  const progress = req.status === "DOWNLOADING" && req.progress != null ? Math.min(1, Math.max(0, req.progress)) : null;
  if (progress === null) return { ...entry, progress };
  const percent = `${Math.floor(progress * 100)}%`;
  return { ...entry, short: percent, label: `${entry.label} ${percent}`, progress };
}

/** A problem report's chip. */
export const reportChip = (status: string): StatusChip => ({ ...(REPORT[status] ?? unknown(status)), progress: null });
