# Photos

`features/photos/` is the viewer's own Photos library: the web's `/photos` (`web/src/routes/photos/`, `web/src/components/photos/`, `web/src/lib/photos/`), plus backing up a phone's camera roll.

- **Photos is a tab (`ShellTab.photos`) for whoever has a library or may start one** (`SessionService.photosAvailable`, from `photoLibrary` and `photoPolicy` in `Bootstrap`; administrators always may). On a phone it takes Downloads' place in the bottom bar, and Downloads moves to a button on You; the rail and sidebar show both. `NavService.lastOnPhotos` reopens the app on whichever side the viewer was last on.
- `PhotosService` holds the library, its policy, its timeline (`main`) and which place is open. It's a lazy singleton reset with the session's other client state.

## Places

Grouped as Google Photos groups them, with the web's names (`photos_places.dart`): Photos (the timeline); Collections, which is People & pets, Places, Albums, Favorites and Sharing, then the utilities (Archive, Locked Folder, Trash, Duplicates).

- **With the sidebar open (`photosInSidebar`) they're under Photos in it** while Photos is the tab, each opening in place (`PhotosService.place`). A phone, a rail or a collapsed sidebar has a "Photos | Collections" switch over the page instead, and Collections is a hub (`CollectionsHub`, led by a face strip) that pushes each as a page of its own.
- The Locked Folder always opens as a pushed page, since leaving it locks it.
- **Each scope is a `ScopedTimeline`** (`photoTimeline`/`photoMonth` with a `PhotoScopeInput`), the web's `Timeline`. `PhotosService.main` is the viewer's own, with device photos merged in; a page makes its own for any other scope. The server behind them is the `TimelineApi` in DI, which tests replace.

## Header and persistent actions

- **Every Photos page's header comes from `photos_header.dart`**: `PhotosBar` as a page's app bar, or `PhotosHeader` where the header scrolls with the page (the timeline, the hub). Don't hand-roll one, or put an `NfPageBar` on a Photos page.
- It's back (on desktop too, whenever the page was pushed), the title with an optional face or cover, a line under it, the page's own actions, then what every Photos page offers (Search where Photos starts, Upload when there's a library, the gear), and the page's overflow (`onMore`) last. A place opened in place gets the timeline's large title; a pushed page gets a page bar's.
- **A phone's bar is Google Photos'**: back, at most two of the page's own actions, and the overflow, with the title large under the bar. Upload, the gear and the page's secondary actions (`more`, as `PhotosMenuItem`s) are behind the overflow there, so a long album name isn't cut short. A page whose heading already names it (a person's) passes `titled: false`.
- Upload's progress (`UploadTray`) shows in the shell under every Photos page, not inside one.

## Search and settings

- **Photos has no search box of its own.** The app's Search looks in Photos when entered from Photos (`NavService.searchPhotos`, until its chip is cleared), and otherwise shows the photos that match above the titles, for whoever has Photos.
- Searching Photos lists the people, pets, places and albums whose names match above the photos (`intelligence/search_names.dart`, ranked as the web's `lib/photos/find.svelte.ts`), read from the queries People, Places and Albums already make.
- **Photos settings are You → Photos** (`photos_settings.dart`), and the gear pushes the same section over whichever Photos page it's on. Library-wide settings, privacy defaults, the Locked Folder's passphrase, export and import, and this phone's backup (`BackupSettings`, shared with `BackupScreen`) all live there.

## Timeline

- **Every month's count comes first** (`photoTimeline`), so the list is its full height at once; a month's photos (`photoMonth`) are read when one of its stand-in rows is built, which the list's cache extent puts a screen and a half ahead.
- **The timeline is one `SliverVariedExtentList` of fixed-height rows** (`timeline_layout.dart`): a month's heading, its justified rows (`justify.dart`, a port of `web/src/lib/photos/layout.ts`), or rows standing in at its estimated height. Every extent is known up front, so the scrubber jumps anywhere at once.
- As months above the screen settle from estimated to real heights, `PhotoTimeline` moves the scroll by the difference, so the month at the top of the screen holds still.
- `photoLibraryEvents` announces finished thumbnails/previews (`ASSET_DERIVED`) and settled edits (`EDIT_SETTLED`) over the live WebSocket; `ScopedTimeline` reloads the affected loaded month on push and falls back to `_followPending` polling only while the WebSocket is down.
- ThumbHashes decode in Dart (`thumbhash.dart`, a port of the web's) into a cached `ThumbHashImage` per hash.
- `/photos/assets/...` URLs come signed in `thumbUrl`, `previewUrl` and `originalUrl`. Load them through `photoImage`, which keeps the token out of the disk cache's key and the owner's version `v` in it, so a picture made again is fetched again. All of a photo's URLs share one `v`, which is how `previewCacheKey` finds a preview's key from its thumbnail's.
- **On a phone, device photos the library lacks are merged into their months** with a "not backed up" badge (`mergeTimeline`); one the library has by `deviceAssetId` shows once, as the library's.
- **A device photo draws the system's thumbnail** (`devicePicture`), and where the system can't make one (JPEG XL on Android), its original decoded here (`deviceStill`), so a photo shows before it's backed up whatever its format.

- **Within a month photos are grouped by day** (`DayHeading`), each day justified on its own, in the zone it was taken in when the camera said (`dayKeyOf`). A month not read yet estimates a day heading for every six photos.

- **Memories** (`memories/`) sit in the timeline's heading, which grows by their row. A story's timing is `StoryClock`, fed frame times by a ticker: a photo's five seconds start once it's on screen, and a hold or Pause stops them.

## Picking and acting

- `PhotoSelection` is the web's `Selection`, plus dragging: a long press picks the photo under it, dragging on picks everything between, and what it passes and comes back from returns to how it was. Near an edge the list scrolls under the finger. A day's check picks the day; on desktop a tile's check shows on hover.
- **`ScopeController` (`scope_view.dart`) is what a view can do**, from its selection bar and its viewer alike. Only the viewer's own photos change (`ownerId`); anyone else's, a partner's or an album member's, can only be saved. A change is applied to the view (`settle`, the web's `belongs`) and to `main`, so the timeline follows changes made elsewhere without reading every month again.
- Dates are edited as a shift (`shiftMinutes`), a single photo too: the `DateTime` scalar is sent in UTC, which would replace the camera's own offset.
- Merged partner photos carry their owner's initial (`PhotosService.ownerName`, from `photoPartners`).

## Viewer

- Pushed full-window. Swipe between photos, pinch or double-tap to zoom (paging stops while zoomed), drag down to close; arrows and keys step on desktop.
- **It follows a live list** (`openPhotoViewer(items, item, actions:)`): a photo that leaves the view (archived, trashed, locked away) gives way to the next, and the viewer closes when none are left. Its actions come from the view's `ScopeController`, the first few in the bar and the rest behind More.
- **Videos play in the app's player through a session** (`PlaybackService.playPhoto`, `startPhotoPlayback` with the device's capabilities): the original directly where libmpv decodes it, which is nearly always, else transcoded live; no progress is kept. A trimmed video plays its trimmed cut through `playFile`. Their frame shows `posterUrl`; a video's `previewUrl` is its file, not a picture.
- **Details come from `photoDetails`** (`photo_details.dart`), one signal per photo, shared by the viewer, its info, the editor and the album's likes. A mutation's answer updates it (`update`, `put`) rather than each part reading again; a pending edit listens to `photoLibraryEvents` (`EDIT_SETTLED`, with 900ms polling only while the WebSocket is down) until its picture is made, and the view under the viewer then settles the new tile.
- **What a capture shows is `CaptureState`**: the clip plays while held (once) or toggled on (looping), a burst's or Top Shot's frame stands in for the cover, and picking one stops the clip. Clips (`ClipView`) have a muted player of their own, never the app's, drawn on black of the clip's shape: media_kit's Linux texture carries no alpha worth trusting.
- Animations play from their originals: GIF and WebP as images, an animated AVIF through `ClipView`, as a still's decoder shows one frame.
- **A photo's own files are drawn through `photoStill`** (`utils/stills/`), whatever format they were taken in: Top Shot frames in the strip, and originals. Only a frame nothing here reads (RAW) is left out of the strip.
- Panoramas open as a sphere (`PanoramaView`, `shaders/panorama.frag`), from the edit or the original where it's a still (not RAW), else the preview, at most 4096 px a side on a phone and 8192 elsewhere. While it shows, drags and arrow keys look about rather than page.
- Opened from an album (`ScopeController.social`), the heart is the album's like for the photo, a favorite moves under More, and its comments sit beside it or in a sheet.

## Editor

`editor/` is the web's editor. The recipe and its geometry (`recipe.dart`) are `web/src/lib/photos/edit/recipe.ts` ported, and the preview is `shaders/photo_edit.frag`, the web's `render.ts` shader, both by the formulas in `noflex-server/src/photos/edit.rs`: change all of them together. `test/photo_edit_recipe_test.dart` holds the port to the web's own numbers for a fixed recipe; recompute them from `recipe.ts` (esbuild it and run it under node) when the formulas change.

- The source is `originalPreviewUrl`, decoded once; uniforms come from `EditUniforms`, in the shader's order after `uOut`. Each filter swatch has a shader of its own.
- `EditorState` keeps undo: a slider or a drag changes the recipe live and lands once when let go.
- Saving or reverting pops the editor with the photo as the server answered; the viewer follows the edit to its picture.

## Shared albums

`social/` is the web's `social.svelte.ts`. `AlbumSocial` follows `photoAlbumActivity` through `LiveQuery` (polling only while the socket can't deliver) and reads every thread it has handed out again when the activity changes. The panel opens beside the album on windows 1100 wide and up, in a sheet otherwise. Looking at the album marks it seen after a moment, which is what clears the Albums grid's "new" badge.

## Search, people, places, duplicates

`intelligence/` is the web's `/photos/search`, `/people`, `/places` and `/duplicates`.

- **A person's, a place's, a map dot's and a search's photos are a `PhotoSet`** (`photo_set.dart`): handed to a `ScopedTimeline` as months it already has, so they get the timeline's layout, picking, selection bar and a viewer over just them (`ScopeKind.found`). A view's own actions lead the bar (`extraActions`), as "Not them" on a person's page.
- Search and duplicates keep `PhotoGrid`, whose viewer can only save: search is ranked by relevance and duplicates by group, not by date.
- **Tapping a dot or a cluster on the map picks its photos**, shown beside the map 900 wide and up and under it narrower, behind a chip that puts the places back. Only the viewer zooms the map. The points carry no pictures, so a pick reads its photos by id (`readPhotos`, `photoAssets` in requests of 500); with nothing picked the pane lists places rather than whatever is in view.

- **The map draws itself.** The server proxies an OpenMapTiles style under `/photos/map/` (signed-in requests; `noflex-map://x` is `/photos/map/x`). `PlacesMap` reads the style's raster source (shaded relief, for the world as a whole) and its vector tiles (`mvt.dart`, a small Mapbox Vector Tile reader) and draws water, land, boundaries, roads and place names in the style's colours, rather than bringing in a map library for one page. No `photoMap` (the plugin off) shows the list alone.
- Partner sharing limited to people picks them with `PeoplePicker`.
- **People and Search carry `AnalysisNote`** (`analysis_note.dart`, the web's `AnalysisNote.svelte`) from `photoAnalysis`: models not set up on this server, photos still being read, photos that couldn't be. It says nothing once all's read, so an empty page means nothing was found; People's empty state says when the models aren't there at all. Kinds are handled by name and a failed read shows no note, so a server that knows more than the app doesn't break the page.

## Cards

Album, person and place cards follow `WorkCard` (`photo_cards.dart`): the picture lifts under a pointer rather than tinting, and a long press, a right click or the ⋮ a pointer reveals opens the card's menu, a sheet on a phone and a dialog with room.

- An album's actions are `album_menu.dart`, shared by its card and its page, and offer only what the viewer's role permits. Sheets that need the whole album read `photoAlbum` first.
- A person's or pet's are `openClusterMenu` (`people_page.dart`): open, rename, hide, merge into another of the same kind.

## Saving

- On a phone, saving puts each original in the gallery (`photo_manager`'s editor; iOS is asked for add-only access, `NSPhotoLibraryAddUsageDescription`). On a computer it goes to Downloads, or `~/Downloads` where the desktop names no user folders; several go as one zip the server streams (`preparePhotoDownload`), as does a month from its heading.
- **Every save asks first what to leave out** (`download_privacy.dart`, the web's download step): "Remove location", on by default, and "Remove all other details", which takes location with it. The choice goes to the server as `strip` (a zip) or `&strip=` on a file's URL, which rewrites only metadata as it streams; it's remembered per device, apart for downloads and for the library export, which keeps location by default as the owner's own backup. Never strip in the app: the server also holds back what a share doesn't include, whatever the app asks.
- A file the server sends as something else (a RAW whose details can't be removed comes as its JPEG preview) is saved under the extension its `Content-Disposition` names (`sentExtension`).
- "Export your library" (Photos settings) is `preparePhotoDownload(library: true)`, saved where zips go.
- An album's owner chooses in its members sheet whether members see where its photos were taken, and the partner share has the same switch; both are off by default.
- Public links are made and copied here; they open on the web (`/s/{token}`), so the app has no viewer for them.

## Locked Folder

`locked/`: the web's `/photos/locked`.

- `LockedFolderService` holds whether it's set up and until when this session has it unlocked, and its photos while it is. It's a lazy singleton reset with the session.
- **It locks itself**: when the server's ten minutes run out, when the app is hidden (`AppLifecycleListener.onHide`), when its page is left, and when another tab is chosen. Locking forgets its photos at once, before the server answers. A system picker it opens itself (adding photos) runs inside `holdOpen`, or picking would lock it.
- **Its pictures never reach the disk cache.** `photoImage(url, sealed: true)` draws from memory only (`NetworkImage`), and locking evicts them (`forgetSealedImages`). Moving photos in takes whatever the timeline had cached of them out of the disk cache too (`forgetCachedPictures`).
- On Android the window is `FLAG_SECURE` while its page is open (`dev.noflex.app/secure` on `MainActivity`): no screenshots, recordings or app-switcher preview. iOS has no such flag.
- Adding photos straight in uploads them with `locked: true` from its own queue, which goes with the page. Its checksum pre-check asks with `locked: true` too, where only what's in the folder counts; a file `beginPhotoUpload` finds out in Photos is moved in instead.
- Locking also stops a video of it in the app's player, full window or mini (`ActivePlayback.sealed`), and every lock starts a new lifetime: an unlock or a read answered after it is dropped, and an unlock the server granted meanwhile is locked again.

## Takeout

`takeout.dart` is the web's `TakeoutImport`: name the archives to `beginTakeoutImport`, then `PUT` each to its URL, carrying on from `HEAD`'s `Upload-Offset` after a drop. The sender lives on `PhotosService`, so closing the sheet doesn't stop it; live import progress arrives over `photoImports` with polling only as a WebSocket-down fallback.

## Uploads

`backup/upload_queue.dart` is the web's `upload.svelte.ts`, with the server, the transfer and the hashing as seams; tests drive it with fakes.

- Each file is hashed (SHA-256 in an isolate), checked in batches of 500 with `photoChecksumsPresent`, then begun (`beginPhotoUpload`) and sent as one `PUT` of the whole file to the signed URL with `Content-Type: application/octet-stream`.
- **The pre-check's `restore` is for deliberate uploads only**: picked, shared and Locked Folder uploads pass it, so a photo the library keeps only as its storage-saver copy goes again and gets its original back (`RESTORE`). Camera-roll backup leaves it off, or it would undo every discard the storage saver made.
- **`RESUME` means `HEAD` the URL for `Upload-Offset`**, then `PUT` with `Content-Range: bytes {offset}-*/{size}`. The server skips bytes before its offset that are sent again, so sending the whole file is also correct, only slower.
- `PHOTO_QUOTA_EXCEEDED` halts the whole queue (`halted`) until it's retried.
- Files picked on desktop, and files shared from another app, go through `PhotosService.uploads` in process (`HttpTransport`).
- **On a phone, Upload opens `DevicePickerPage`** (`device_picker.dart`), a grid of the gallery through `photo_manager`, not the system's pickers: those hand over copies, which on iOS can't reach the camera roll's originals and on Android lose GPS without `ACCESS_MEDIA_LOCATION`. Picked assets are read as backup reads them (`deviceUploadSources`), a Live Photo's clip beside its still.
- **An upload can be bound for an album** (`add(..., albumId:)`, "Add photos" → "From this device" on an album you can add to). The album is fixed on the item; once it's in the library the queue itself adds it, batched per album a moment after a burst, wherever the viewer is by then, and `PhotosService.albumGained` tells the album's page to read again. `EXISTING` adds the library's copy (its `workId`), so an album-bound item skips the pre-check. The server's 201 names the new `workId`. A failed add is the item's `albumError`, apart from a failed upload, and Retry adds it again without sending it.

## Camera-roll backup

`PhotoBackupService` follows the session and backs up for whoever is in with a library, on Android and iOS only.

- **Turning backup on asks what to back up first** (`backup_choice.dart`), and nothing goes up until the viewer confirms. The camera's own album is chosen to begin with (`DeviceAlbum.isCamera`: Android's `DCIM/Camera`, iOS's Recents), and any other album can be added. Android's album of everything is never offered: it holds screenshots, screen recordings and whatever apps save. `BackupSettings.albumIds` is null until the choice is made, standing for the camera's, which is also what the timeline merges in meanwhile.

- **`photo_manager` reads the device**: Android asks `READ_MEDIA_*` and `ACCESS_MEDIA_LOCATION` (without it the system strips GPS); iOS `NSPhotoLibraryUsageDescription`. Limited access backs up what was chosen, and the backup page offers to choose more. Originals are read with `loadFile(isOrigin: true)`, which fetches from iCloud first.
- **`BackupIndex` keeps device asset id → checksum, size, name and backed-up**, per account, as JSON under the support folder. An asset whose modified time moved is hashed again. Only a checksum the library answered for marks one backed up: a device id the library knows says nothing of which revision, or which phone, its copy came from, so a reinstall hashes the roll again.
- `beginPhotoUpload` gets the `deviceAssetId` and the device's creation time as `takenAt`, except on Android where MediaStore has no `datetaken` (`addedNotTaken`): it leaves that empty for a camera that recorded no offset, photo_manager then reports when the file was added, and the server would trust that over the camera's clock.
- **A Live Photo's clip goes up too** (iOS only: Android's motion photos carry theirs inside the file), indexed under `liveClipKey(id)` beside its still; the server pairs them by ContentIdentifier whichever lands first. Freeing up space waits until both are backed up.
- `RESTORE` from `beginPhotoUpload` brings back a discarded original: it's sent whole, as `NEW` is, and counted as restored.
- **Fresh uploads are system background transfers** (`background_downloader` `UploadTask`, binary `PUT`, group `photoUploads`), so they finish with the app suspended; a resume goes in process, since a background upload can only send the whole file. `DownloadsService` owns `FileDownloader().updates`, so the backup listens with `registerCallbacks` for its group.
- **Each task is named for its account** (`photo:{account}:{key}`): the downloader's records outlive the app and every profile on the phone shares them. What's still going isn't sent twice (`reconcileUploadRecords`); a finished record proves nothing, since it keeps no HTTP status and the server answers 202 to an upload cut short, so the checksum check decides what landed.
- Switching profile disposes of the queue, and its work in flight stops before reaching the server again. Dropping an album from backup drops what it had waiting (`UploadQueue.retain`).
- Wi-Fi only and charging only pause the queue in the app (charging through the `dev.noflex.app/power` channel), and become the background task's constraints.
- **The headless run is `runPhotoBackupOnce`** (`backup_background.dart`), under `dev.noflex.app.photoBackup`: a periodic WorkManager task on Android, a `BGProcessingTask` on iOS that asks for the next after each run. It follows `background_sync.dart`'s rules: it stands down while the foreground stamp is fresh, and reads the tokens itself. It hashes, checks, begins and hands transfers to the system, then exits. Its engine is a second one, whose plugins `AppDelegate` registers through `WorkmanagerPlugin.setPluginRegistrantCallback`, and iOS asks for the next run even after one fails (`runThenReschedule`).
- WorkManager has one dispatcher per process: `services/background_work.dart` tells the smart sync and the backup apart by identifier.
- **Free up space asks the library just before deleting** (`photoOriginalsHeld`, `free_up.dart`): a device copy goes only when the library keeps its current bytes exactly, by checksum, a Live Photo's clip as well as its still, outside the trash and the Locked Folder. The index only picks what to ask about. The prompt says plainly which the library keeps only as storage-saver copies once their originals go, and it asks once more after the viewer agrees. Then `PhotoManager.editor.deleteWithIds`; the system confirms too.

## Share sheet

- Android's "Upload to NoFlex" is an intent filter on `MainActivity` for `SEND`/`SEND_MULTIPLE` of `image/*` and `video/*`. `MainActivity` copies what's shared into the cache off the main thread (a shared URI lasts only as long as its intent) and hands the paths over `dev.noflex.app/share`; `share_intake.dart` waits for someone with a library to be in. No plugin: `receive_sharing_intent` 1.9 needs Android SDK 37, which the flake lacks, and 1.8 no longer builds.
- iOS has no share extension: it would be its own target, with an app group to hand files across.
