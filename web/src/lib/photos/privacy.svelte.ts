// SPDX-License-Identifier: AGPL-3.0-only
//
// What a download leaves out of its files. Before anything is saved, a
// short step (`components/photos/DownloadStep.svelte`, mounted once in the
// Photos layout) asks; the server rewrites the files' metadata as they
// stream, never re-encoding them, and never sends a viewer more than their
// share allows whatever they ask.

/** What `preparePhotoDownload(strip:)` takes; `null` keeps everything. */
export type Strip = "LOCATION" | "ALL" | null;

/** A download step's two choices. */
export interface StripChoice {
  location: boolean;
  details: boolean;
}

/** `download`: saving photos, which leaves location out unless told. `export`: the whole library, a backup, which keeps it. */
export type StepKind = "download" | "export";

const DEFAULTS: Record<StepKind, StripChoice> = {
  download: { location: true, details: false },
  export: { location: false, details: false },
};

const keyOf = (kind: StepKind) => `noflex.photos.strip.${kind}`;

/** The last choice made on this device for `kind`, or its default. */
export function remembered(kind: StepKind): StripChoice {
  try {
    const saved = JSON.parse(localStorage.getItem(keyOf(kind)) ?? "null");
    if (saved && typeof saved.location === "boolean" && typeof saved.details === "boolean") return saved;
  } catch {
    // Storage blocked or garbled: the default stands.
  }
  return { ...DEFAULTS[kind] };
}

/** Keep `choice` as this device's default for `kind`: the step offers it next time. */
export function remember(kind: StepKind, choice: StripChoice): void {
  try {
    localStorage.setItem(keyOf(kind), JSON.stringify(choice));
  } catch {
    // Not remembered this time; nothing else depends on it.
  }
}

export const stripOf = (choice: StripChoice): Strip => (choice.details ? "ALL" : choice.location ? "LOCATION" : null);

/** `url` (a photo's own file) asking the server to leave `strip` out of it. */
export function withStrip(url: string, strip: Strip): string {
  return `${url}${url.includes("?") ? "&" : "?"}strip=${strip ? strip.toLowerCase() : "none"}`;
}

/** What the step shows: `others` when some photos aren't the viewer's own. */
export interface StepRequest {
  kind: StepKind;
  others?: boolean;
}

interface Pending extends StepRequest {
  choice: StripChoice;
  resolve: (strip: Strip | undefined) => void;
}

class DownloadStep {
  /** The request waiting for an answer, while the step is open. */
  pending = $state<Pending | null>(null);
  /** The last request, kept while the step closes so its words don't change as it goes. */
  shown = $state<Pending | null>(null);

  /** Ask what to leave out; `undefined` when the viewer backs out. */
  ask(request: StepRequest): Promise<Strip | undefined> {
    this.pending?.resolve(undefined);
    return new Promise((resolve) => {
      this.pending = { ...request, choice: remembered(request.kind), resolve };
      this.shown = this.pending;
    });
  }

  /** Go ahead with `choice`, remembering it for next time. */
  confirm(choice: StripChoice): void {
    const pending = this.pending;
    if (!pending) return;
    remember(pending.kind, choice);
    this.pending = null;
    pending.resolve(stripOf(choice));
  }

  cancel(): void {
    const pending = this.pending;
    this.pending = null;
    pending?.resolve(undefined);
  }
}

export const downloadStep = new DownloadStep();
