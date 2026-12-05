# noflex-graphql

The canonical GraphQL schema and its resolvers, the only API clients use.

## Schema

- Schema changes regenerate `tests/snapshots/schema.graphql` (`NOFLEX_UPDATE_SNAPSHOTS=1 cargo test -p noflex-graphql --test it schema_snapshot`); the drift test fails otherwise, and the web and Flutter clients validate against it.
- **A mutation that removes something returns what it removed**, never a `Boolean`, so clients can drop it from their caches by id. Make it nullable where removing nothing isn't an error.

## Errors

- **A client sees only messages written for it.** Engine, subprocess and filesystem text (SQL, constraint names, paths, ffprobe and ffmpeg output) is logged and answered with `internal server error`, code `INTERNAL` (`src/error.rs`).
- Convert with `.map_err(gql_err)`, never `Error::new(e.to_string())` or `format!("…{e}")`. `gql_err` takes a `ClientError`, which decides by type: `StorageError::{NotFound, Conflict, InvalidInput}` keep their message, the other variants, `anyhow`, `io` and `serde_json` errors become `internal`.
- A new error type that reaches a resolver implements `ClientError`, mapping its internal variants to `internal(…)`. A service trait returns its own typed error, not `anyhow` (`PlaybackError`, `LiveTvServiceError`).
- `RedactInternalErrors` is the backstop for `?`: async-graphql turns any `Display` error into its message and keeps the original as `source`, which the extension classifies the same way. Don't rely on it; it only knows the types `source_is_internal` names.

## Live feeds

- **State that changes on its own is pushed, never polled.** `serverActivity`, `activeStreams`, `scannerStatus` and `searchIndexStatus` are subscriptions with their query's name and type, each a `Feed` (`src/live.rs`). One task reads while anyone subscribes, faster while work is under way and sooner after a `DomainEvent` that changes it, and pushes only a value that differs (`PartialEq`), so a subscriber costs a socket, not a read. New ones follow the pattern; their query stays as clients' fallback.
- **A view each subscriber pages or filters** shares a cheap `Feed` that only says something changed, and each subscriber re-reads its own view on each change (`changes`): `optimizedVersions(first, after)` and `optimizedVersionStats` ride one digest of the counts and running jobs' progress.
- **An append-only ring** (`recentLogs`, `pluginEvents`) pushes only what's new, as `…Added(after, filters)` batches, newest first (`tail`): first what followed `after`, which closes the gap since the client's query, then each batch as the ring grows, at most one a second. The ring keeps its newest sequence in a `watch` set under its own lock, so nothing reads while it's quiet and a reader that sees `n` finds every entry up to `n`.

## Server folders

- **Clients pick paths on the server with `directoryListing`, opening where `folderPlaces` suggests** (`src/filesystem.rs`): the existing libraries' parent folders, then `/media`, `/mnt`, `/srv` and `/Volumes` where they exist. Paths are normalized lexically, so symlinks keep the names they were browsed by. On Windows the top level is the drives (`path` is empty).

## Users and sessions

- **`User.name` is for showing, `User.username` for signing in.** `name` falls back to `username`, so show `name` everywhere except where someone needs the credential or has to tell two people apart: admin lists show both, as anyone can choose any name. Key on `id`; a username can change.
- **`setProfilePicture` re-encodes to a 512 px JPEG** (`src/profile.rs`), for size and so nothing but pixels survives. The bytes live in `user_avatars`, apart from `users`, which every request reads. AVIF and HEIC go through ffmpeg first, as `image` can't read them, forced to the `mov` demuxer with only the `file` protocol so an upload can't point it anywhere else, and under a timeout.
- **A PIN opens a session; it never makes one.** `unlockSession` takes the refresh token a device already holds as well as the PIN, so four digits can't be guessed from anywhere else, and the fifth wrong one revokes the session. `User.hasPin` is all that's readable; the hash is `user_pin_hash`'s.
- **A locked session is locked on the server.** `lockSession` stamps `sessions.locked_at`, and `principal_from_jwt_checked`, `refreshSession` and the byte routes all refuse it, so the tokens a shared device keeps for whoever stepped away are worth nothing without the PIN. Removing a PIN opens what it locked.
- **`rememberedProfiles` is the one read a refresh token authenticates**, for a sign-in screen's tiles. It rotates nothing, and signs each picture for no session so a locked one still shows.
- A device code is approved as the caller, or by an administrator as anyone (`authorizeDeviceCode(userId:)`), which the activity log records as `auth.device_approved_for`.
- `Device.client` and `Session.client` are free text alongside the name, as a model or hostname often doesn't say what something is. Clients read both through `lib/ts/device.ts`.
- Account deletion and server reset span this crate, storage and the server; see [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#erasure).

## NoFlex Connect

- **Connect is in memory.** `ConnectHub` (`src/connect.rs`) holds who is listening and what they last said. A command is for a device listening now: none is queued and nothing survives a restart.
- **Online means both** a `deviceCommands` subscription and a `reportDeviceState` call within 40 s, since a TV unplugged mid-stream never closes its socket. A device listens in one place: a second subscription replaces the first.
- **A command names a Work**, not a file: the receiving device picks the version it plays best, as it would on its own. `editionId` and `mediaFileId` are only for a viewer's explicit pick.
- Every operation goes through `owned_device`: a viewer reaches their own devices and no one else's.
