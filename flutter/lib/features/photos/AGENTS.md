# Photos

`features/photos/` is the viewer's own Photos library: the web's `/photos` (`web/src/routes/photos/`, `web/src/components/photos/`, `web/src/lib/photos/`).

- **Photos is a tab (`ShellTab.photos`) for whoever has a library or may start one** (`SessionService.photosAvailable`, from `photoLibrary` and `photoPolicy` in `Bootstrap`; administrators always may). On a phone it takes Downloads' place in the bottom bar, and Downloads moves to a button on You; the rail and sidebar show both. `NavService.lastOnPhotos` reopens the app on whichever side the viewer was last on.
- `PhotosService` holds the library, its policy and its months. It's a lazy singleton reset with the session's other client state.

## Timeline

- **Every month's count comes first** (`photoTimeline`), so the list is its full height at once; a month's photos (`photoMonth`) are read when one of its stand-in rows is built, which the list's cache extent puts a screen and a half ahead.
- **The timeline is one `SliverVariedExtentList` of fixed-height rows** (`timeline_layout.dart`): a month's heading, its justified rows (`justify.dart`, a port of `web/src/lib/photos/layout.ts`), or rows standing in at its estimated height. Every extent is known up front, so the scrubber jumps anywhere at once.
- As months above the screen settle from estimated to real heights, `PhotoTimeline` moves the scroll by the difference, so the month at the top of the screen holds still.
- Pictures are made just after a photo lands and nothing announces them, so a month with photos lacking thumbnails reads itself again a few times (`_followPending`), as the web does.
- ThumbHashes decode in Dart (`thumbhash.dart`, a port of the web's) into a cached `ThumbHashImage` per hash.
- `/photos/assets/...` URLs come signed in `thumbUrl`, `previewUrl` and `originalUrl`. Load them through `photoImage`, which keeps the token out of the disk cache's key.

## Viewer

- Pushed full-window. Swipe between photos, pinch or double-tap to zoom (paging stops while zoomed), drag down to close; arrows and keys step on desktop.
- **Videos play in the app's player** through `PlaybackService.playFile`: the signed original, with no session and no progress kept.

## Uploads

`backup/upload_queue.dart` is the web's `upload.svelte.ts`, with the server, the transfer and the hashing as seams; tests drive it with fakes.

- Each file is hashed (SHA-256 in an isolate), checked in batches of 500 with `photoChecksumsPresent`, then begun (`beginPhotoUpload`) and sent as one `PUT` of the whole file to the signed URL with `Content-Type: application/octet-stream`.
- **`RESUME` means `HEAD` the URL for `Upload-Offset`**, then `PUT` with `Content-Range: bytes {offset}-*/{size}`. The server skips bytes before its offset that are sent again, so sending the whole file is also correct, only slower.
- `PHOTO_QUOTA_EXCEEDED` halts the whole queue (`halted`) until it's retried.
- Files picked here go through `PhotosService.uploads` in process (`HttpTransport`).
