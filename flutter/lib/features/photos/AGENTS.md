# Photos

`features/photos/` is the viewer's own Photos library: the web's `/photos` (`web/src/routes/photos/`, `web/src/components/photos/`, `web/src/lib/photos/`), plus backing up a phone's camera roll.

- **Photos is a tab (`ShellTab.photos`) for whoever has a library or may start one** (`SessionService.photosAvailable`, from `photoLibrary` and `photoPolicy` in `Bootstrap`; administrators always may). On a phone it takes Downloads' place in the bottom bar, and Downloads moves to a button on You; the rail and sidebar show both. `NavService.lastOnPhotos` reopens the app on whichever side the viewer was last on.
- `PhotosService` holds the library, its policy and its months. It's a lazy singleton reset with the session's other client state.

## Timeline

- **Every month's count comes first** (`photoTimeline`), so the list is its full height at once; a month's photos (`photoMonth`) are read when one of its stand-in rows is built, which the list's cache extent puts a screen and a half ahead.
- **The timeline is one `SliverVariedExtentList` of fixed-height rows** (`timeline_layout.dart`): a month's heading, its justified rows (`justify.dart`, a port of `web/src/lib/photos/layout.ts`), or rows standing in at its estimated height. Every extent is known up front, so the scrubber jumps anywhere at once.
- As months above the screen settle from estimated to real heights, `PhotoTimeline` moves the scroll by the difference, so the month at the top of the screen holds still.
- Pictures are made just after a photo lands and nothing announces them, so a month with photos lacking thumbnails reads itself again a few times (`_followPending`), as the web does.
- ThumbHashes decode in Dart (`thumbhash.dart`, a port of the web's) into a cached `ThumbHashImage` per hash.
- `/photos/assets/...` URLs come signed in `thumbUrl`, `previewUrl` and `originalUrl`. Load them through `photoImage`, which keeps the token out of the disk cache's key.
- **On a phone, device photos the library lacks are merged into their months** with a "not backed up" badge (`mergeTimeline`); one the library has by `deviceAssetId` shows once, as the library's.

## Viewer

- Pushed full-window. Swipe between photos, pinch or double-tap to zoom (paging stops while zoomed), drag down to close; arrows and keys step on desktop.
- **Videos play in the app's player** through `PlaybackService.playFile`: the signed original, with no session and no progress kept.

## Uploads

`backup/upload_queue.dart` is the web's `upload.svelte.ts`, with the server, the transfer and the hashing as seams; tests drive it with fakes.

- Each file is hashed (SHA-256 in an isolate), checked in batches of 500 with `photoChecksumsPresent`, then begun (`beginPhotoUpload`) and sent as one `PUT` of the whole file to the signed URL with `Content-Type: application/octet-stream`.
- **`RESUME` means `HEAD` the URL for `Upload-Offset`**, then `PUT` with `Content-Range: bytes {offset}-*/{size}`. The server skips bytes before its offset that are sent again, so sending the whole file is also correct, only slower.
- `PHOTO_QUOTA_EXCEEDED` halts the whole queue (`halted`) until it's retried.
- Files picked on desktop, and files shared from another app, go through `PhotosService.uploads` in process (`HttpTransport`).

## Camera-roll backup

`PhotoBackupService` follows the session and backs up for whoever is in with a library, on Android and iOS only.

- **`photo_manager` reads the device**: Android asks `READ_MEDIA_*` and `ACCESS_MEDIA_LOCATION` (without it the system strips GPS); iOS `NSPhotoLibraryUsageDescription`. Limited access backs up what was chosen, and the backup page offers to choose more. Originals are read with `loadFile(isOrigin: true)`, which fetches from iCloud first.
- **`BackupIndex` keeps device asset id → checksum, size, name and backed-up**, per account, as JSON under the support folder. An asset whose modified time moved is hashed again. Assets it doesn't know are first asked about by id (`photoDeviceAssetsPresent`), so a reinstall doesn't hash the whole roll.
- `beginPhotoUpload` gets the `deviceAssetId` and the device's creation time as `takenAt`, except on Android where MediaStore has no `datetaken` (`addedNotTaken`): it leaves that empty for a camera that recorded no offset, photo_manager then reports when the file was added, and the server would trust that over the camera's clock.
- **Fresh uploads are system background transfers** (`background_downloader` `UploadTask`, binary `PUT`, group `photoUploads`), so they finish with the app suspended; a resume goes in process, since a background upload can only send the whole file. `DownloadsService` owns `FileDownloader().updates`, so the backup listens with `registerCallbacks` for its group.
- What finished while the app was away is read from the downloader's records (`_syncWithDownloader`), and what's still going isn't sent twice.
- Wi-Fi only and charging only pause the queue in the app (charging through the `dev.noflex.app/power` channel), and become the background task's constraints.
- **The headless run is `runPhotoBackupOnce`** (`backup_background.dart`), under `dev.noflex.app.photoBackup`: a periodic WorkManager task on Android, a `BGProcessingTask` on iOS that asks for the next after each run. It follows `background_sync.dart`'s rules: it stands down while the foreground stamp is fresh, and reads the tokens itself. It hashes, checks, begins and hands transfers to the system, then exits.
- WorkManager has one dispatcher per process: `services/background_work.dart` tells the smart sync and the backup apart by identifier.
- **Free up space** deletes device copies the index says the library has, through `PhotoManager.editor.deleteWithIds`, after saying how much it frees; the system confirms too.

## Share sheet

- Android's "Upload to NoFlex" is an intent filter on `MainActivity` for `SEND`/`SEND_MULTIPLE` of `image/*` and `video/*`. `MainActivity` copies what's shared into the cache off the main thread (a shared URI lasts only as long as its intent) and hands the paths over `dev.noflex.app/share`; `share_intake.dart` waits for someone with a library to be in. No plugin: `receive_sharing_intent` 1.9 needs Android SDK 37, which the flake lacks, and 1.8 no longer builds.
- iOS has no share extension: it would be its own target, with an app group to hand files across.
