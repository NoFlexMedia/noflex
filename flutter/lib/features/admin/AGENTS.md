# Administration

`features/admin/` is the web's Administration page: one section list beside the open section, or leading to it on a phone.

- The entry shows only for `viewer.isAdmin`: in the sidebar, and on the You screen for widths without one.
- The open section is a signal rather than a route, so unfolding keeps the place.
- Each section asks for what it needs and stops when it's closed. Only the libraries, users and plugins (`AdminController.admin`) and the live host sample (`LiveStatus`) are shared.
- **Admin queries and subscriptions use `FetchPolicy.NoCache`**, or the normalized cache would keep every log line and stream forever.
- Status the server pushes on change (`activeStreams`, `scannerStatus`, `searchIndexStatus`, `optimizedVersionStats`, `optimizedVersions`) is followed with `LiveQuery`, as the GraphQL section of [`flutter/AGENTS.md`](../../../AGENTS.md) describes.
- Logs and plugin events use `Tail`, which puts what the server captures after the first page in front of it (`merged`), and falls back to polling the first page as `LiveQuery` does.
- `ScanFollower` (`scan_follower.dart`) follows a library scan; onboarding refreshes Home when `ScanFollower.found` (works the scan has added) changes.
- A plugin's homepage is shown as text to copy, not opened (see Conventions in [`flutter/AGENTS.md`](../../../AGENTS.md)).
