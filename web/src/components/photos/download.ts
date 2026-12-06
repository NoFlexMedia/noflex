// SPDX-License-Identifier: AGPL-3.0-only
//
// Saving photos, after asking what to leave out of them: a zip the server
// readies as a signed link, which the browser downloads as it streams
// without holding it in memory, or one file by its own URL.

import { PreparePhotoDownloadStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { downloadStep, type StepRequest, type Strip, withStrip } from "$lib/photos/privacy.svelte.js";
import { mediaUrl } from "$lib/tokens.js";

type What = { workIds: string[] } | { month: string } | { library: true };

function save(url: string, name: string): void {
  const link = document.createElement("a");
  link.href = mediaUrl(url);
  link.download = name;
  document.body.append(link);
  link.click();
  link.remove();
}

/** Download `workIds`, a month (`YYYY-MM`) of the timeline or the whole library as one zip, leaving out `strip`. */
export async function downloadZip(what: What, strip: Strip): Promise<void> {
  const data = await request(new PreparePhotoDownloadStore(), { ...what, strip });
  const { url, fileName } = data.preparePhotoDownload;
  save(url, fileName);
}

/**
 * Ask what to leave out, then download `what` as one zip; nothing when the
 * viewer backs out. `step` says whose photos they are and where to ask.
 */
export async function downloadPhotos(what: What, step: Omit<StepRequest, "kind"> = {}): Promise<void> {
  const strip = await downloadStep.ask({ kind: "library" in what ? "export" : "download", ...step });
  if (strip === undefined) return;
  await downloadZip(what, strip);
}

/** Ask what to leave out, then save one of a photo's files (`url`) as `name`. */
export async function downloadFile(url: string, name: string, step: Omit<StepRequest, "kind"> = {}): Promise<void> {
  const strip = await downloadStep.ask({ kind: "download", ...step });
  if (strip === undefined) return;
  save(withStrip(url, strip), name);
}
