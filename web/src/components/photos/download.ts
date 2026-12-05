// SPDX-License-Identifier: AGPL-3.0-only
//
// Saving photos as a zip: the server readies a signed link, and the
// browser downloads it as it streams, without holding it in memory.

import { PreparePhotoDownloadStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { mediaUrl } from "$lib/tokens.js";

/** Download `workIds`, or a month (`YYYY-MM`) of the timeline, as one zip. */
export async function downloadPhotos(what: { workIds: string[] } | { month: string }): Promise<void> {
  const data = await request(new PreparePhotoDownloadStore(), what);
  const { url, fileName } = data.preparePhotoDownload;
  const link = document.createElement("a");
  link.href = mediaUrl(url);
  link.download = fileName;
  document.body.append(link);
  link.click();
  link.remove();
}
