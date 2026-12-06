// SPDX-License-Identifier: AGPL-3.0-only

// Which of a video's files this browser plays. Phones record HEVC, which
// some browsers can't decode (Firefox, Chrome on Linux), and the server's
// copy is AV1, which older Safari can't: so each file says its codecs and
// the browser is asked.

type VideoFile = { role: string; origin: string; mime: string; url: string; codecs?: string | null };

// The copy made for browsers first: it's smaller to stream, and at the
// storage saver's quality looks the same. Then the original, then a clip
// cut out of a motion photo.
const ORDER = ["OPTIMIZED", "UPLOAD", "EXTRACTED"];

let probe: HTMLVideoElement | null = null;

/** Whether this browser says it may play `file`; one not probed yet is tried. */
export function playsHere(file: VideoFile): boolean {
  if (!file.codecs) return true;
  probe ??= document.createElement("video");
  return probe.canPlayType(`video/mp4; codecs="${file.codecs}"`) !== "";
}

export type Playable = {
  /** The file to play, or null when the browser plays none of them. */
  file: VideoFile | null;
  /** Whether a copy for browsers may still come: there's none yet. */
  copyToCome: boolean;
};

/** The file of `role` (`PRIMARY` for a video, `MOTION` for a capture's clip) to play here. */
export function playable(files: readonly VideoFile[] | null | undefined, role: string): Playable {
  const videos = (files ?? [])
    .filter((file) => file.role === role && file.mime.startsWith("video/"))
    .sort((a, b) => ORDER.indexOf(a.origin) - ORDER.indexOf(b.origin));
  return {
    file: videos.find(playsHere) ?? null,
    copyToCome: !videos.some((file) => file.origin === "OPTIMIZED"),
  };
}
