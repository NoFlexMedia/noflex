# Downloads

`features/downloads/` keeps titles on the device: transfers, the offline manifest, smart downloads and the headless sync.

- `background_downloader` owns transfers natively: URLSession background tasks on iOS and macOS, WorkManager or UIDT on Android, isolates on Windows and Linux.
- `DownloadsService` keeps a JSON manifest (`OfflineStore`) and mirrors updates into signals.
- `smart_planner.dart` decides what to fetch and evict. The server ranks and enforces the budget (`smartDownloads`); the client enforces Wi-Fi, as the schema says.
- Only what the server put here (`OfflineOrigin.smart`) can be evicted. What the viewer chose stays until they remove it.
- A manual download asks `deviceDownload`. When that's null, the server has nothing ready for this device and an export job can stand in.
- The target folder setting is hidden on iOS. Android lists its app-specific volumes, including SD cards, which need no permission. Desktop gets a folder picker.

## Accounts

- **Downloads belong to an account.** Each has `offline/<user id>/` (`offlineDirectory`) for its manifest and files, and a folder of its own (`Name [id]`) inside one the viewer chose. A transfer's id starts with the user's, since the downloader is one for the device.
- `DownloadsService` holds the active account's manifest only. An update for anyone else's transfer is dropped, and their manifest catches up from the downloader's records when they're back (`_syncWithDownloader`), as it does after the app was suspended.
- **Locking a profile stops its transfers** (`hold`), and opening it restarts them (`_release`): download URLs carry the session's tokens, which the lock refuses. Transfers keep their URLs, valid again once the PIN is in.
- A reconcile that finishes after someone else became active stops rather than writing into their manifest.
- The headless sync fetches for the active account, and for nobody while the app sits on "Who's watching?".
- Signing out removes that account's downloads and nobody else's, as does removing someone whose session ended (`removeAccount`). An ended session keeps them for when they sign in again. Changing server removes everyone's (`removeEveryone`).

## Smart transcode marks and offline copies

- A mark (`features/account/smart_marks_section.dart`, You → Smart transcoding) tells the server to prepare a title next. It isn't a download: what comes to the phone is still the Downloads section's business.
- "Mark for smart transcoding" applies to every device with smart transcoding on; "Smart transcode for this device" to this one, whatever its setting. The two are independent.
- Offline copies (`ExportJob` in the API, `features/account/exports_section.dart`) are stream copies, so they keep the original's codecs. A copy lives on the server that made it, so You → Offline copies asks every connected server.
- Finished copies of one edition and format share a file across users; removing one deletes the file only once nobody else holds it.

## Linked servers

- A linked server's title downloads from that server, whose administrator can refuse: ask `serverInfo.downloadsAllowed` of the server the title came from.
- The manifest keeps only its `serverId`, never its key. `workOf` gets the `ServerRef` back from the session, and progress queued offline waits until that server is known again.
- Smart downloads stay on the home server.

## iOS

iOS gives no guarantees about when an app runs, so nothing depends on Dart running.

- Everything wanted is enqueued at once as URLSession background tasks, which the system finishes with the app suspended or terminated, relaunching it to report back. Force-quitting cancels them.
- `Config.resourceTimeout` is 7 days (default 4 hours), set before the first task runs, because a task's timer includes waiting for Wi-Fi. Download URLs carry 7-day tokens for the same reason.
- Wi-Fi only is `requiresWiFi` (`allowsCellularAccess = false`); the system holds the task until Wi-Fi returns.
- Discovering new titles uses `BGAppRefreshTask` through workmanager (`background_sync.dart`, `scheduleSmartSync`; the identifier is in `Info.plist` and `AppDelegate.swift`), which runs when iOS sees fit, possibly rarely. The app also reconciles on launch, on regaining a network, after playback, and every 30 minutes while open.
- Files live in Application Support, excluded from iCloud backup. Paths are stored relative because the container moves between launches.
- The headless sync stands down while the app is on screen (a stamp it clears on pause), and the app reloads the manifest and tokens on resume. Two copies of the manifest would overwrite each other, and two refreshes of one token look like replay to the server, which revokes the session.
