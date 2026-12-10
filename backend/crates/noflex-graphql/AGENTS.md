# noflex-graphql

The canonical GraphQL schema and its resolvers, the only API clients use.

## Schema

- A schema change regenerates `tests/snapshots/schema.graphql` (`NOFLEX_UPDATE_SNAPSHOTS=1 cargo test -p noflex-graphql --test it schema_snapshot`); the drift test fails otherwise, and the web and Flutter clients validate against it.
- **A mutation that removes something returns what it removed**, never a `Boolean`, so clients can drop it from their caches by id. Nullable where removing nothing isn't an error.

## Errors

- **A client sees only messages written for it.** Engine, subprocess and filesystem text (SQL, paths, ffmpeg output) is logged and answered with `internal server error`, code `INTERNAL` (`src/error.rs`).
- Convert with `.map_err(gql_err)`, never `Error::new(e.to_string())` or `format!("…{e}")`. A new error type that reaches a resolver implements `ClientError`, mapping its internal variants to `internal(…)`; a service trait returns its own typed error, not `anyhow`.
- `RedactInternalErrors` is only a backstop for `?`: it knows just the types `source_is_internal` names.

## Live feeds

- **State that changes on its own is pushed, never polled.** Such a query gets a subscription of the same name and type, built on a `Feed` (`src/live.rs`), which reads once for every subscriber and pushes only a changed value. A paged view re-reads per subscriber on a shared change signal (`changes`); an append-only ring pushes only what's new (`tail`). The query stays as clients' fallback.

## Photos sharing

- **A user is found to share an album with by their exact username** (`person_named`, `src/photos/albums.rs`) **or, for an owner who may read `shareDirectory`, by id** (`users::listed_person`, which answers an id it won't take, real or not, as it does a refused caller). A name nobody goes by counts against the caller in `LoginThrottle`, so names can't be fished for. Partner shares take a username only.
- **`publicPhotoShare` is the only resolver that shows content without an account** (`src/photos/sharing.rs`). It answers only a token from `noflex_auth::sign_link_token`, derived from the link's id (storage keeps nothing that opens a link), answers an unknown and an expired link alike with null, checks a password under `LoginThrottle` before signing anything, and returns `SharedPhoto`, which has no place, camera or file. Keep it that narrow: anything added to `SharedPhoto` is public.
- **Likes and comments are an album's people's alone** (`src/photos/social.rs`): anyone else, an administrator too, gets "album not found". `publicPhotoShare` shows comments only on an album link its owner turned them on for (`setPhotoShareLinkComments`), as `SharedComment`: the author's shown name, the text and when; never likes. A mutation that changes what an album's activity shows calls `album_changed`, and each `photoAlbumActivity` subscriber reads the feed again for itself, ending once it's out of the album.
- **`PhotoAsset.location` is a resolver, not a field**: its owner sees it, anyone else only where `photo_location_shown` says (`setPhotoAlbumShareLocation`, `setPartnerShareLocation`, `sharePhotoLibrary(shareLocation:)`), and the server strips it from the files they're served to match. `place`, places, the map and search read only the caller's own library. Keep any new field that says where a photo was taken behind the same check.
- Photos are changed only by their owner: every organizing mutation passes the caller as `owner` and storage drops the rest, so an album member or partner gets back an empty list rather than an error.

## Playlists

- **Every playlist resolver asks `authed_playlist_for` with what it needs** (`Need::Listen`, `Edit` or `Own`, `src/collections.rs`): someone it isn't shared with gets "playlist not found", as for a missing row. A field on `Playlist` checks `Playlist::access_for`.
- **People to share with are found by exact username (`photos::person_named`), among `playlistShareContacts`, or in `shareDirectory`** for a caller who may read it: `sharePlaylist(userId:)` takes anyone else only through `users::listed_person`, as albums do.
- **A whole-list write passes its editor** (`set_playlist_items(.., Some(editor))`), so entries they can't see stay; only the server's own writes pass `None`.

## Users and sessions

- **The server lists its accounts only to administrators (`users`) and, for sharing, to those an administrator allows** (`shareDirectory`, `src/users.rs`, gated on `User::may_browse_people` read from the caller's row; anyone else gets `FORBIDDEN`). It answers `SharePerson`: id, name, username and picture. Keep it that narrow, and never add a field of the account to it.
- **`User.name` is for showing, `User.username` for signing in.** Show `name` everywhere except where someone needs the credential or has to tell two people apart (admin lists show both, as anyone can choose any name). Key on `id`; a username can change.
- **A PIN unlocks a session a device already holds; it never makes one.** `unlockSession` takes the refresh token too, and the fifth wrong PIN revokes the session.
- **A locked session is locked on the server** (`sessions.locked_at`): `principal_from_jwt_checked`, `refreshSession` and the byte routes refuse it.
- **`rememberedProfiles` is the one read a refresh token authenticates**, for a sign-in screen's tiles; it rotates nothing.
- Account deletion and server reset span this crate, storage and the server; see [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#erasure).

## Photos

- **The Locked Folder is per session.** `PhotoCaller` carries the request's session, and a locked photo shows (`photoAsset`, `lockedPhotos`, `preparePhotoDownload`) only while `PhotoVaultService::locked_folder_unlocked_until` says that session holds it open. A caller without a session (an API key) can't unlock.
- Resolvers decide who may act; `PhotoVaultService` (`src/photos/service.rs`) holds keys, files and signed byte URLs. Administrators reach import paths and counts and the server's key files, never a library's contents.

## NoFlex Connect

- **Connect is in memory** (`src/connect.rs`): a command is for a device listening now, never queued, and nothing survives a restart.
- **A command names a Work**, not a file: the receiving device picks the version it plays best. `editionId` and `mediaFileId` are only for a viewer's explicit pick.
- Every operation goes through `owned_device`, so a viewer reaches only their own devices.
- **Plugins' `host-music` is answered by `MusicApi`** (`src/music_api.rs`), through the same storage, helpers and events as the music resolvers, and its queue saves tell the schema's `PlayQueueHub`, which the server shares with it.
- **A play queue is the server's, never a device's** (`src/play_queue.rs`): Connect hands one over by id (`castQueueToDevice`), and the device that plays it reports where it is with `playQueuePosition`, so another device can pick it up. Every change to a queue goes through `change`, which bumps its version and tells `playQueue` subscribers.
