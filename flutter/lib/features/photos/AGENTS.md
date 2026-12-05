# Photos

`features/photos/` is the viewer's own Photos library: the web's `/photos` (`web/src/routes/photos/`, `web/src/components/photos/`, `web/src/lib/photos/`), plus backing up a phone's camera roll.

- **Photos is a tab (`ShellTab.photos`) for whoever has a library or may start one** (`SessionService.photosAvailable`, from `photoLibrary` and `photoPolicy` in `Bootstrap`; administrators always may). On a phone it takes Downloads' place in the bottom bar, and Downloads moves to a button on You; the rail and sidebar show both. `NavService.lastOnPhotos` reopens the app on whichever side the viewer was last on.
- `PhotosService` holds the library, its policy, its timeline (`main`) and which place is open. It's a lazy singleton reset with the session's other client state.

## Places

The web's `PhotosNav`: Photos, Albums, Sharing, Favorites, Archive, Trash and the Locked Folder (`photos_places.dart`).

- **Once there's room they're a strip over the page**, switching in place. On a phone it's Photos and Library, as Google Photos has, and Library (`LibraryPage`) lists the rest, each pushed as a page of its own. Places other tracks add (search, people, places, duplicates, memories) join `PhotosPlace` and the Library list.
- The Locked Folder always opens as a pushed page, since leaving it locks it.
- **Each scope is a `ScopedTimeline`** (`photoTimeline`/`photoMonth` with a `PhotoScopeInput`), the web's `Timeline`. `PhotosService.main` is the viewer's own, with device photos merged in; a page makes its own for any other scope. The server behind them is the `TimelineApi` in DI, which tests replace.

## Timeline

- **Every month's count comes first** (`photoTimeline`), so the list is its full height at once; a month's photos (`photoMonth`) are read when one of its stand-in rows is built, which the list's cache extent puts a screen and a half ahead.
- **The timeline is one `SliverVariedExtentList` of fixed-height rows** (`timeline_layout.dart`): a month's heading, its justified rows (`justify.dart`, a port of `web/src/lib/photos/layout.ts`), or rows standing in at its estimated height. Every extent is known up front, so the scrubber jumps anywhere at once.
- As months above the screen settle from estimated to real heights, `PhotoTimeline` moves the scroll by the difference, so the month at the top of the screen holds still.
- Pictures are made just after a photo lands and nothing announces them, so a month with photos lacking thumbnails reads itself again a few times (`_followPending`), as the web does.
- ThumbHashes decode in Dart (`thumbhash.dart`, a port of the web's) into a cached `ThumbHashImage` per hash.
- `/photos/assets/...` URLs come signed in `thumbUrl`, `previewUrl` and `originalUrl`. Load them through `photoImage`, which keeps the token out of the disk cache's key.
- **On a phone, device photos the library lacks are merged into their months** with a "not backed up" badge (`mergeTimeline`); one the library has by `deviceAssetId` shows once, as the library's.

- **Within a month photos are grouped by day** (`DayHeading`), each day justified on its own, in the zone it was taken in when the camera said (`dayKeyOf`). A month not read yet estimates a day heading for every six photos.

## Picking and acting

- `PhotoSelection` is the web's `Selection`, plus dragging: a long press picks the photo under it, dragging on picks everything between, and what it passes and comes back from returns to how it was. Near an edge the list scrolls under the finger. A day's check picks the day; on desktop a tile's check shows on hover.
- **`ScopeController` (`scope_view.dart`) is what a view can do**, from its selection bar and its viewer alike. Only the viewer's own photos change (`ownerId`); anyone else's, a partner's or an album member's, can only be saved. A change is applied to the view (`settle`, the web's `belongs`) and to `main`, so the timeline follows changes made elsewhere without reading every month again.
- Dates are edited as a shift (`shiftMinutes`), a single photo too: the `DateTime` scalar is sent in UTC, which would replace the camera's own offset.
- Merged partner photos carry their owner's initial (`PhotosService.ownerName`, from `photoPartners`).

## Viewer

- Pushed full-window. Swipe between photos, pinch or double-tap to zoom (paging stops while zoomed), drag down to close; arrows and keys step on desktop.
- **It follows a live list** (`openPhotoViewer(items, item, actions:)`): a photo that leaves the view (archived, trashed, locked away) gives way to the next, and the viewer closes when none are left. Its actions come from the view's `ScopeController`, the first few in the bar and the rest behind More.
- **Videos play in the app's player** through `PlaybackService.playFile`: the signed original, with no session and no progress kept.

## Saving

- On a phone, saving puts each original in the gallery (`photo_manager`'s editor; iOS is asked for add-only access). On a computer it goes to Downloads, or `~/Downloads` where the desktop names no user folders; several go as one zip the server streams (`preparePhotoDownload`), as does a month from its heading.
- Public links are made and copied here; they open on the web (`/s/{token}`), so the app has no viewer for them.

## Locked Folder

`locked/`: the web's `/photos/locked`.

- `LockedFolderService` holds whether it's set up and until when this session has it unlocked, and its photos while it is. It's a lazy singleton reset with the session.
- **It locks itself**: when the server's ten minutes run out, when the app is hidden (`AppLifecycleListener.onHide`), when its page is left, and when another tab is chosen. Locking forgets its photos at once, before the server answers. A system picker it opens itself (adding photos) runs inside `holdOpen`, or picking would lock it.
- **Its pictures never reach the disk cache.** `photoImage(url, sealed: true)` draws from memory only (`NetworkImage`), and locking evicts them (`forgetSealedImages`). Moving photos in takes whatever the timeline had cached of them out of the disk cache too (`forgetCachedPictures`).
- On Android the window is `FLAG_SECURE` while its page is open (`dev.noflex.app/secure` on `MainActivity`): no screenshots, recordings or app-switcher preview. iOS has no such flag.
- Adding photos straight in uploads them with `locked: true` from its own queue, which goes with the page.

## Takeout

`takeout.dart` is the web's `TakeoutImport`: name the archives to `beginTakeoutImport`, then `PUT` each to its URL, carrying on from `HEAD`'s `Upload-Offset` after a drop. The sender lives on `PhotosService`, so closing the sheet doesn't stop it; imports are polled while one is under way.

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
