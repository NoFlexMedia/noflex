# Downloads

`features/downloads/` keeps titles on the device: transfers, the offline manifest, smart downloads and the headless sync.

- `background_downloader` owns transfers natively (URLSession, WorkManager or UIDT, isolates on desktop). `DownloadsService` keeps a JSON manifest (`OfflineStore`) and mirrors updates into signals.
- `smart_planner.dart` decides what to fetch and evict. The server ranks and enforces the budget (`smartDownloads`); the client enforces Wi-Fi.
- Only what the server put here (`OfflineOrigin.smart`) is evicted. What the viewer chose stays until they remove it.
- **Word a download by what it's for through `OfflineUse`** (`download_models.dart`): ready to watch, read or listen, never "watch" for a book. The finished notification's title is each task's `metaData`, set from it in `enqueueTransfer`.
- Offline copies (`ExportJob`) are stream copies kept on the server that made it, so You → Offline copies asks every connected server. Smart transcode marks prepare a title on the server; neither is a download.

## Accounts

- **Downloads belong to an account**: `offline/<user id>/` (`offlineDirectory`) for its manifest and files, and a transfer id that starts with the user's, since the downloader is one for the device.
- `DownloadsService` holds the active account's manifest only; anyone else's catches up from the downloader's records when they're back (`_syncWithDownloader`).
- **Locking a profile stops its transfers** (`hold`) and opening it restarts them (`_release`): their URLs carry the session's tokens, which the lock refuses.
- Signing out or Remove deletes that account's downloads only; an ended session keeps them. Changing server removes everyone's.

## Linked servers

- A linked server's title downloads from that server, which may refuse: ask `serverInfo.downloadsAllowed` there.
- The manifest keeps only its `serverId`, never its key; `workOf` gets the `ServerRef` back from the session. Smart downloads stay on the home server.

## iOS

iOS gives no guarantees about when an app runs, so nothing depends on Dart running.

- Everything wanted is enqueued at once as URLSession background tasks, which the system finishes with the app suspended or terminated. Force-quitting cancels them.
- Download URLs carry 7-day tokens to match `Config.resourceTimeout`, as a task's timer includes waiting for Wi-Fi.
- New titles are found by `BGAppRefreshTask` through workmanager (`background_sync.dart`; its identifier is in `Info.plist` and `AppDelegate.swift`, and `services/background_work.dart` dispatches it), which runs when iOS sees fit. The app also reconciles on launch, on regaining a network, after playback, and every 30 minutes while open.
- **The headless sync stands down while the app is on screen**, and the app reloads the manifest and tokens on resume: two refreshes of one token look like replay to the server, which revokes the session.
