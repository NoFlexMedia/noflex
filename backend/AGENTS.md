# Rust Backend

All Rust lives in `backend/` under a single Cargo workspace. Run cargo from here, inside `nix develop`. First-party WASM plugins in `plugins/` sit **outside** the workspace — they target `wasm32-wasip3`.

## Build/Lint/Test Commands

```bash
cargo build --all-targets                              # Build everything
cargo test --workspace                                 # Run all tests (or: cargo nextest run --workspace)
cargo test -p <crate>                                  # Test one crate
cargo nextest run -p noflex-storage-turso --test conformance  # Storage conformance suite
cargo fmt --all                                        # Format (nightly rustfmt via $RUSTFMT)
cargo clippy --workspace --all-targets -- -D warnings  # Lint
cargo xtask plugin-build <name>                        # Build a plugin + embed its manifest
cargo xtask plugin-dev <name>                          # ...and symlink it into the local plugin dir
cargo xtask third-party check|sync|source <out>        # Third-party code the apps ship; see packaging/AGENTS.md
```

The dev shell routes `rustc` through a shared `sccache`; see [`docs/GIT_WORKTREES.md`](../docs/GIT_WORKTREES.md).

## Layout

A crate's `lib.rs` is the right starting point.

- `noflex-core` — domain enums, typed IDs, plugin provider traits (`src/providers/`), shared errors.
- `noflex-storage` — `Storage` trait, storage-shape domain types, query DTOs, conformance suite (`test_suite.rs`).
- `noflex-storage-<engine>` — one backend per engine (Turso today), owning its `migrations/`.
- `noflex-graphql` — canonical GraphQL schema and resolvers; the SDL snapshot lives in `tests/snapshots/schema.graphql`.
- `noflex-scanner` — filesystem walker, Plex-style filename/folder parser, local artwork discovery.
- `noflex-metadata` — shared metadata helpers (payload application, merging). Providers ship as plugins.
- `noflex-transcoder` — ffmpeg subprocess manager, playback decisions, HLS planning.
- `noflex-segments` — pure intro, recap and credits detection: Chromaprint alignment, consensus across episodes, chapter titles. Its `README.md` records what was measured.
- `noflex-auth` — accounts, sessions, tokens.
- `noflex-plugin-wit` — the canonical WIT world; single source of truth for the plugin ABI.
- `noflex-plugin-host` — Wasmtime runtime: registry, dispatch, hot-reload, audit.
- `noflex-plugin-sdk` — plugin-author crate: bindings macro, caching and singleflight helpers.
- `noflex-server` — the binary: config, wiring, HTTP routes, background workers.

## Dependencies

- Versions are defined once in `backend/Cargo.toml` `[workspace.dependencies]`; crates use `{ workspace = true }`.
- List `noflex-*` crates first, then external dependencies.
- Time is `time` (`OffsetDateTime`). Never `chrono`.
- No ORMs. Storage backends write SQL and prepared statements directly.

## Code Style

- `cargo fmt` enforces nested, `StdExternalCrate`-grouped imports. Don't hand-format imports; always run `cargo fmt --all` after finishing edits.
- Use `#[derive(...)]` for common traits (`Clone`, `Debug`, `PartialEq`, ...). Shared state is `Arc<T>`.
- snake_case for functions and variables, CamelCase for types and enums.
- Public APIs take typed newtypes over `Uuid` (v7), never a raw `Uuid` — see `WorkId`.
- Prefer trait implementations, then inherent methods and associated functions, over standalone free functions.
- Document every `pub` and `pub(crate)` item, and significant private ones, with stdlib-bar Rustdoc: a precise contract for the caller — preconditions, errors, edge cases, ownership — in terse Markdown with intra-doc links. If the signature already says it, delete the sentence.
- No panicking `unwrap()`/`expect()` outside tests and obvious static initialization. Library code returns `Result`.
- Justify any `#[allow(clippy::...)]` with a one-line comment above it. No blanket allows.
- Unit tests live in an inline `#[cfg(test)] mod tests` at the bottom of the file; cross-crate and end-to-end tests live in the crate's `tests/`.

## Error Handling

| Use Case                  | Error Type                                        | Reason                                      |
| ------------------------- | ------------------------------------------------- | ------------------------------------------- |
| Library crates            | Custom `thiserror` enum                           | Stable API, specific variants               |
| Storage backends          | Engine errors mapped to the shared `StorageError` | Engine types never leave the backend crate  |
| GraphQL resolvers         | `async_graphql::Error`                            | Client-safe messages, `code` extensions     |
| Binary edge (server main) | `anyhow::Result`                                  | Simple propagation with `.context()`        |

Resolver errors must not leak internals (paths, SQL, stack traces). Log the detail before converting it.

## Logging

- Keep incidental values (IDs, counts, paths, states) in named `tracing` fields, not interpolated into messages: `tracing::warn!(plugin = %id, error = %e, "metadata fetch: dispatch failed")`. `%` for `Display`, `?` for `Debug`.
- Report a failure once along its propagation path: helpers return contextual errors, the handler logs. Keep breadcrumbs for errors that are retried or swallowed.
- Never log credentials, tokens, or full egress URLs.

## Architecture Invariants

Don't break these without an architecture discussion in the PR description.

### Storage

- The `Storage` trait is backend-agnostic: no SQL, engine types, or row types in its surface. Methods are operation-level (`upsert_work`, `search_hybrid`), never query-level (`execute`).
- Pagination uses opaque cursors, never `OFFSET`/`LIMIT`.
- Migrations are per-backend, applied in lexical order, idempotent.
- Model subtypes with Class Table Inheritance (CTI) whenever relevant. The parent table holds the shared columns and a `kind` discriminator; each subtype's table holds only what's specific to it, with a primary key that references the parent `ON DELETE CASCADE`. See `media_streams` and `video_streams` in `noflex-storage-turso`.
- Every backend passes the shared conformance suite. New `Storage` methods get conformance tests.
- **Turso runs in MVCC mode; every write is a `transact!` on a `Lane`** (`noflex-storage-turso/src/transaction.rs`). `Lane::Concurrent` (`BEGIN CONCURRENT`) is the default: a write-write conflict surfaces as `StorageError::Transient` and the whole operation reruns, so it must touch nothing but the database.
- **`Lane::Serial` runs alone, for deletes of referenced rows and checks spanning rows.** MVCC catches only write-write conflicts: an insert referencing a row a concurrent transaction deletes commits dangling (foreign keys don't help), and two writers acting on each other's stale reads both commit. `Storage::begin` is serial, as the scanner's transactions prune.
- Storage-shape domain types (`Library`, `Work`, `Edition`, `HistoryRow`, ...) derive `async_graphql::SimpleObject` in their home crate and are used directly by GraphQL — no `XxxGql` mirrors, `pub type` aliases, or re-tagging `From` impls. The trait surface itself stays GraphQL-free.

### Scanner

- **Probes run ahead; writes stay in walk order.** `noflex-scanner/src/prefetch.rs` probes new and changed files on background tasks, adding slots while a typical probe stays within 1.5× the quickest and shedding them once probes slow (cores, disk or share saturated, by us or a transcode), never more than one per core. The scan loop plans and writes each file serially.
- **A cold scan is bound by the serial writes and ffprobe's start-up, not the walk.** Measured on 32 cores: ~5 ms a file to write (about a quarter of it the works FTS indexes) and ~0.1 s of CPU a probe, nearly all of it loading `ffmpeg-full`'s ~300 libraries.
- **ffprobe gives up on a whole file when any stream's decoder won't open** (a VobSub header saying `size: 0x0`), and no option skips one. `probe_without_subtitles` then probes a header-only stream copy without subtitle and data streams, mapping indices, container and bitrate back to the source.
- **Plex's extras folders inside a title's folder are skipped** (`EXTRAS_FOLDERS` in `walker.rs`): their files are neither episodes nor films. At a library's top level they're ordinary folders.

### GraphQL

- Domain logic lives behind services and traits, never in HTTP handlers.
- A mutation that removes something returns what it removed, never a `Boolean`, so clients can drop it from their caches by id. Make it nullable where removing nothing isn't an error.
- **State that changes on its own is pushed, never polled.** `serverActivity`, `activeStreams`, `scannerStatus` and `searchIndexStatus` are subscriptions with their query's name and type, each a `Feed` (`noflex-graphql/src/live.rs`): one task reads while anyone subscribes, faster while there's work under way, sooner after a `DomainEvent` that changes it, and pushes only a value that differs (`PartialEq`), so subscribers cost a socket each, not a read. New ones follow the pattern; their query stays as clients' fallback.
  - **A view each subscriber pages or filters** shares a cheap `Feed` that only says something changed, and re-reads its own view on each change (`changes`): `optimizedVersions(first, after)` and `optimizedVersionStats` ride one digest of the counts and running jobs' progress.
  - **An append-only ring** (`recentLogs`, `pluginEvents`) pushes only what's new, as `…Added(after, filters)` batches, newest first (`tail`): what followed `after` at once, which closes the gap since the client's query, then each batch as the ring grows, at most one a second. The ring keeps its newest sequence in a `watch` set under its own lock, so nothing reads while it's quiet and a reader that sees `n` finds every entry up to `n`.
- **Every background sweep reports through a `BackgroundTaskHandle`** (`noflex-plugin-host/src/background.rs`), registered in `main.rs` and listed as `serverActivity.tasks`: a `RunGuard` per run, a `step` with its size when it's known up front, the `Work` in hand, and `RunGuard::admit` in place of `BackgroundGate::admit` so a pressure wait shows. Under sustained pressure a gate admits one item per `max_defer` (10 min), which is what a stuck sweep usually is.
- Schema changes regenerate `noflex-graphql/tests/snapshots/schema.graphql` (`NOFLEX_UPDATE_SNAPSHOTS=1 cargo test -p noflex-graphql --test it schema_snapshot`); the drift test fails otherwise, and the web and Flutter clients validate against it.

### Server folders

- **Clients pick paths on the server with `directoryListing`, opening where `folderPlaces` suggests** (`noflex-graphql/src/filesystem.rs`): the existing libraries' parent folders, then `/media`, `/mnt`, `/srv` and `/Volumes` where they exist. Paths are normalized lexically, so symlinks keep the names they were browsed by; the top level on Windows is its drives (`path` is empty).
- **Storage folders are edited in the user-tier config file** (`noflex-server/src/storage_locations.rs`, with `toml_edit` so comments survive). A key the environment sets, or any key when that file can't be written (NixOS), is locked with a reason saying where to change it. Never write the system-tier file.
- **A new data folder is filled at start, never by the mutation.** `setStorageFolder(DATA)` leaves `.noflex-move-from` naming the old folder, and `relocate_data` runs before every `run`, however the process was restarted, so a server can't come up on an empty folder while its data sits in the old one. It renames entries when it can, rolls back and copies everything before removing anything when it can't, and on failure runs from the old folder and reports `StorageSettings.lastError`.
- **`restartServer` is `Exit::Reload`**: the serve loop reads the config files again and starts `run` in process. Logging isn't set up again, so `log.*` still needs a real restart.

### Search

- Modes are lexical, vector, and hybrid (default). Hybrid fuses both with reciprocal rank fusion.
- **Turso's lexical search is BM25 over Tantivy indexes** (`CREATE INDEX … USING fts`): 1–3-grams for titles and person names, so part of a word matches; whole words for synopses. Titles, credits and synopses are separate queries merged in that order.
- **Turso only consults an FTS index for a single-table query.** A join, an `OR` across two indexes, or a `LIMIT` beside a multi-key `ORDER BY` silently falls back to a scan scoring 0; put each `fts_match` alone in a subquery. Build query strings from quoted words (`LexicalQuery`), never from raw input, which is query syntax.
- Embeddings are computed locally unless an administrator configures an OpenAI-compatible endpoint, which is never a default. Every backend implements `upsert_embedding` and `search_vector`.
- **"Is it still indexing" is `Work.indexing`, never `metadataStatus`.** A work with no match stays `Unconfirmed` for good. `IndexingProgress` is in memory, fed by scan events and the metadata worker, and a rescan or a retry doesn't count as new work. Zero complexity, so cards can afford it.
- **Removing an optimized version doesn't stop the planner wanting it.** It's remade if a mark or a prediction still wants it; that's deliberate, and the admin dialog shows who and takes back marks. `enqueue_optimized_version` refreshes `plan_json` on every plan, so `targets` says who it's for now. Read counts through `optimized_version_stats`: `list_optimized_versions` carries every row's index and probe.
- **Unwanted copies are swept up, not just evicted.** A finished copy no plan has wanted for a day (`SWEEP_AFTER`, `unwanted_since`) and nobody's played in that time goes at the next plan, whatever room is left. Being planned clears the clock, so a prediction flickering doesn't remake a title.
- A vector index belongs to one model. Anything that changes a model's output changes its namespace, and the sweep reindexes; old vectors are pruned only once the new index is complete.

### Users

- **`User.name` is for showing, `User.username` for signing in.** `name` falls back to `username`, so show `name` everywhere except where someone needs the credential or has to tell two people apart: admin lists show both, as anyone can choose any name. Key on `id`; a username can change.
- **`setProfilePicture` re-encodes to a 512 px JPEG**, for size and so nothing but pixels survives. The bytes live in `user_avatars`, apart from `users`, which every request reads. AVIF and HEIC go through ffmpeg first, as `image` can't read them: forced to the `mov` demuxer with only the `file` protocol, so an upload can't point it anywhere else, and on a timeout.
- **A PIN opens a session; it never makes one.** `unlockSession` takes the refresh token a device already holds as well as the PIN, so four digits can't be guessed from anywhere else, and the fifth wrong one revokes the session. `User.hasPin` is all that's readable; the hash is `user_pin_hash`'s.
- **A locked session is locked on the server.** `lockSession` stamps `sessions.locked_at`, and `principal_from_jwt_checked`, `refreshSession` and the byte routes all refuse it, so the tokens a shared device keeps for whoever stepped away are worth nothing without the PIN. Removing a PIN opens what it locked.
- **`rememberedProfiles` is the one read a refresh token authenticates**, for a sign-in screen's tiles. It rotates nothing, and signs each picture for no session so a locked one still shows.
- **A season or episode is rated as its nearest rated ancestor**: its own `parental` tags if it has any, else its season's, else its series'. Providers rate only series. `accessible_work_predicate` (`repo/restrictions.rs`) is the one place a rating is checked; every visibility read goes through it.
- **A device code is approved as the caller**, or by an administrator as anyone (`authorizeDeviceCode(userId:)`), which goes in the activity log as `auth.device_approved_for`.
- **`Device.client` and `Session.client` are free text alongside the name**, as a model or hostname often doesn't say what something is. Clients read both through `lib/ts/device.ts`.
- **Deleting an account is one serial transaction** (`Storage::delete_account`, behind `deleteAccount` and `deleteUser`). The user row goes before the mutation answers, and every session and API key with it. What can't cascade waits in `account_purges` for `PurgeWorker` (`noflex-server/src/erasure.rs`), which runs when woken and at every start: `activity_log` rows, whose actor and subject are free text (rows about them go, and rows where they only acted lose the actor), and their export copies and recordings on disk.
- **A deleted account's devices leave the smart transcoding plan** when the planner is woken: jobs planned for them alone drop at once, and finished copies are swept as any unwanted copy is, so nothing breaks the planner's rules.
- **The last administrator's account only goes with the server**, with `eraseServer` (else `LAST_ADMINISTRATOR`). `request_server_reset` revokes every session, key, device code and invite, and `Erasure` has `ResetGuard` refuse everything but `serverInfo` (`SERVER_RESETTING`). Then `main` restarts `run` in process, and a start with a `server_reset` row erases before anything else opens: `erase_all_data`, then `ResetPaths`, then the row. A server with no users is first-run setup.
- **`works.community_rating` is the store's to derive**: the normalized rating from the work's first `work_ratings` row in `rating_sources` order, which the server rewrites from `metadata.rating_sources` at every start (`set_rating_sources`, rederiving every work). `upsert_work` writes the caller's value only while `WorkField::CommunityRating` is locked, and rederives when the lock comes off, so no stale `Work` read elsewhere can put an old rating back. Never compute it in a service.
- **`erase_all_data` empties every table but `schema_meta` and `server_reset`**, found in `sqlite_schema`, so a new table needs nothing. One that must survive an erasure goes in `KEPT` (`repo/erasure.rs`). On disk, the caches, downloads and recordings are emptied whole, optimized-version folders lose only `version_file` names, and `jwt.key` goes.

### Playback

- **A video encode with a known length is on demand** (`noflex-transcoder/src/segmented.rs`). Its media playlists are whole VOD playlists on a 4 s grid from the start, and a segment is encoded when a player asks for it: a run of ffmpeg starts there and is waited for while the request is within `AHEAD` segments of it. So `startPositionMs` is `0` and the player seeks itself. A copied video stream and live TV stay linear: one ffmpeg from the offset, its own growing playlist.
- **Runs splice because they agree**: timestamps are source time plus `PTS_PAD_SECS` (`-output_ts_offset`, `-use_editlist 0`, `frag_discont`), which gives every run the same init segment. Audio is encoded in runs (`audio_for_runs`), as copied audio ignores the input seek, and `-copyts` misplaces streams of a source that doesn't start at zero.
- **`adaptive` makes the master a ladder**, best first: `ladder_steps` takes the encode's rung, then each smaller 16:9 frame on its own rung, rated by area. `PlaybackSession.qualities` is that ladder for any route, and pinning a quality is asking again with its `bitrateBps` as `maxBitrateBps`, which `within` lands on exactly. The original still plays when the client can play it; leaving it is a new session.
- **Image subtitles burn in by overlay, read from a second opening of the file** (`SubtitleBurnSource::EmbeddedImage`), as the `subtitles` filter draws only text. On the video's input, ffmpeg's sub2video replays the picture at each video packet's pts, so with B-frames cues show late and a PGS clear is dropped. `real_ffmpeg_burns_in_image_subtitles` covers both, and a run started mid-cue.
- **Decode on the GPU only what it proved at startup** (`noflex-transcoder/src/hwdecode.rs`): ffmpeg falls back to the CPU quietly for most codecs but fails outright for AV1, and a decode that falls back hands `hwdownload` frames it refuses, which is how the probe tells. Its clips are 640x360, as Intel's driver crashes on 10-bit AV1 at 256x144.
- **A VAAPI encode keeps the picture on VAAPI surfaces** (`on_vaapi_surfaces`): `format=…|vaapi,hwupload` passes GPU-decoded frames through and uploads CPU-decoded ones, then `scale_vaapi` and a `VaapiTonemap`. On an Arc A380, 4K HDR10 AV1 to 4K AV1 went from 0.44× real time to 6.2×. libplacebo through VAAPI–Vulkan interop loses the device there, and copying frames to it runs at 0.45×, so it isn't used.
- **HDR on VAAPI surfaces is tone-mapped by OpenCL, not the driver** (`VaapiTonemap::OpenCl`, `hwmap` to OpenCL and back): Intel's `tonemap_vaapi` has a fixed curve that crushes shadows (a dark scene averaged luma 12.8 against 24–32 elsewhere). `tonemap_opencl` takes the configured curve at 5.7× real time on that 4K source, but always measures the peak from the frame before, so a run's first frame alone differs. It needs an OpenCL runtime that shares VAAPI surfaces (Intel's compute runtime); `hwdetect::vaapi_tonemap` falls back to `tonemap_vaapi` without one.
- **A run that fails while leaning on the GPU is run again on the CPU** (`fall_back_to_cpu`): `tonemap_vaapi` refuses HDR10 without mastering metadata, which a probe can't see when it's only in the stream, as with Dolby Vision 8.1.
- **Background ffmpeg decodes keyframes only and yields** (`-skip_frame nokey`, `subprocess::background_command` at niceness 10). `-discard nokey` doesn't skip decoding: a trickplay sheet of 4K AV1 took 1,650 s of CPU with it and 7 s with `-skip_frame` and VAAPI decode.
- **Some encodes flag no keyframe at all**, so `subprocess::keyframe_output` decodes every frame when keyframes alone wrote nothing. Otherwise ffmpeg opens its encoder at EOF on the stream's defaults, and a JPEG fails as `Non full-range YUV is non-standard`. Such a 4K AV1 film's trickplay sheet took 340 s with VAAPI decode on an Arc A380.
- A session's files are `v<n>.m3u8`, `v<n>_init.mp4` and `v<n>_<index>.m4s`; ffmpeg's own `v<n>_run.m3u8` is how a run says what it finished, and is never served. A variant nobody asks for in 12 s stops encoding, a session in 2 min, and one untouched in 30 min goes with its files.

### Images

- **Artwork is JPEG, never AVIF**: every TV has to show it, and tvOS's renderer, pre-2022 Tizen and webOS, and Cast can't decode AVIF. A resize keeps its source's format (`noflex-server/src/images.rs`); originals are served untouched.
- **Every JPEG the server writes is jpegli's encoder, through zenjpeg** (`noflex_core::jpeg::encode_rgb`): resizes at `JPEG_QUALITY` 80, movie art, profile pictures, episode thumbnails and trickplay sheets.
- **ffmpeg never writes a JPEG.** A grab ends its filter chain with `subprocess::TO_RGB` and writes a PPM to stdout (`FRAME_TO_STDOUT`), which `frame`/`frame_jpeg` read. ffmpeg's `mjpeg` stores BT.709 YUV that decoders read as BT.601, and `TO_RGB`'s `full_chroma_int` is worth 7–10 SSIMULACRA2 points. Frames of HDR (PQ or HLG) sources are tone-mapped to SDR as they're scaled (`subprocess::sdr_scale`; movie art has its own `frame_filter`), or they come out grey and washed out.
- **[`docs/IMAGE_ENCODING.md`](../docs/IMAGE_ENCODING.md) measured the choice**: zenjpeg is within a point of C++ jpegli, and q80 is about 85% of the `image` crate's bytes at a slightly higher SSIMULACRA2. The `jpegli` crate's C++ build breaks `cargo zigbuild`'s link. Rerun the doc's comparison before changing the encoder or a quality. It also has the AVIF measurements for photo libraries.
- **SVT-AV1 is pinned twice:** in `packaging/ffmpeg/pipeline/scripts.d/50-svtav1.sh` for the release ffmpeg, and as a `flake.nix` override for Nix's `ffmpeg-full`. Move them together.

### Segments

- **An edition's segments are rows per source** (`edition_segments`: manual, audio, video), and `Edition::segments_shown` shows each kind from its most trusted source: manual, chapter, audio, video. Chapter titles are read from `chapters_json` on every read, never stored. A source replaces only its own rows (`replace_edition_segments`).
- **A source may have several segments of a kind**, never overlapping: credits a mid-credits scene splits are two. A manual segment from 0 to 0 says the edition has none of its kind, hiding what detection found.
- **Video detection reads text on black** (`noflex-segments/src/video.rs`, measured in its `README.md`): keyframes of the last 25% of a film's or episode's first part (at most 30 minutes), run edges placed on 4 fps frames decoded between keyframes, kept only when they close the file. It finds credits only, for films and for episodes audio misses; it never reads text over a picture. Rerun `examples/video_credits.rs` before changing a threshold.
- **Audio detection is Chromaprint, chosen by measurement** (`noflex-segments/README.md`): Panako, Wang and Haitsma–Kalker started later or ended earlier on real episodes. Don't swap hashes without rerunning `examples/evaluate.rs`.
- **Prints are per media file version** (`audio_prints`, keyed by `media_source_fingerprint`): the first part's head and tail, 12 minutes or 40% of the runtime each. A file with no audio gets empty prints, so it isn't decoded again.
- **Detection runs per series from stored prints** (`SegmentWorker`): any new print redetects its series, each episode against the 8 nearest in viewing order, another edition of the same episode excluded. A stretch needs 2 neighbours once 3 are compared, which keeps recaps out; edges are the neighbours' median.
- An intro starting within 3 s of the file's start starts at 0, and one over 200 s isn't one. Credits ending within 3 s of the end run to it; ending earlier, a scene follows.
- **The picture is searched once per media file version** (`video_scans`, keyed like `audio_prints`), and what's found replaces the edition's video segments. A failed pass backs off its edition for a day without holding up the other pass.
- `detectEditionSegments` forgets the edition's prints and scans and wakes the worker; what it shows stays until detection replaces it.
- **Clients decide skip and Up Next with `lib/ts/segments.ts`** (`offerAt`; Flutter ports it): Up Next only once credits or a preview run to the end, so a post-credits scene is never skipped by it. Play completion is the first credits' start.

### Connect

- **NoFlex Connect is in memory.** `ConnectHub` (`noflex-graphql/src/connect.rs`) holds who is listening and what they last said. A command is for a device listening now: none is queued and nothing survives a restart.
- **Online means both** a `deviceCommands` subscription and a `reportDeviceState` call within 40 s, since a TV unplugged mid-stream never closes its socket. A device listens in one place: a second subscription replaces the first.
- **A command names a Work**, not a file: the receiving device picks the version it plays best, as it would on its own. `editionId` and `mediaFileId` are only for a viewer's explicit pick.
- Every operation goes through `owned_device`: a viewer reaches their own devices and no one else's.

### Plugins

- **Plugins are WASM components.** First-party providers (TMDb, TVDB, MusicBrainz) ship as `.wasm` too; the server has no native `MetadataProvider`, so first-party code exercises the plugin ABI on every startup.
- **One instance per plugin** (WASI 0.3 native async). Plugins own their concurrency, batching, and rate limiting.
- **Plugins never see `Storage`.** Data access goes through narrow, named host imports (`host-library.lookup-work-by-id`). Add an import per query type; never a general query interface.
- **A plugin writes only what is marked as its own** (`library_writes.rs`): tag assignments sourced `plugin:<id>` in namespaces its manifest claims (never `CORE_TAG_NAMESPACES`, never another loaded plugin's), collections keyed by (plugin, key) one per library, and `user_data` parts tagged with it in `played_source`/`rating_source`/`favorite_source`. Each import has its own capability; user state is bound to the call's principal like `read-for-user`. At most `MAX_BATCH` (500) items a call.
- **Imported user state is never echoed.** `UserStateImported` maps to no scrobble or notify event, and `user-history` hides from a plugin what it imported; a local write clears the source (the `CASE`s in `user_data::UPSERT`). An import within `SAME_PLAY` (1 h) of the recorded play is the same viewing, so a scrobble coming back isn't exported twice. Imports only add: newer wins, play counts take the max.
- **A detached collection stays the administrator's.** `detached_plugin_collections` remembers (plugin, key, library) so syncs skip it, and `remove_plugin_data` keeps both; it deletes the plugin's tags and owned collections, never imported user state.
- **Plugins own egress.** The host never fetches provider URLs itself; network access goes through `host-net`, allowlisted and audit-logged. The one exception is the embeddings endpoint an administrator configures, whose URL comes from them and not from a plugin.
- **Models run in the host.** Plugins bring the tokenizer and prompts and call `host-inference`; the operator chooses the device. WASM can't reach an accelerator, and a plugin holding the GPU couldn't coordinate with transcodes.
- **Provider-exclusive fetch.** `fetch()` runs on exactly one candidate per work; fields never mix across providers. Fall back to the next candidate only on `fetch()` failure.
- **Credit follows the data.** `metadata.attribution()` (or `ratings.attribution()` for a plugin without `metadata`) is stored per plugin in `provider_attributions` when it loads and outlives the plugin. `Work.metadata_provider`, `Image.provider` and `WorkRating.provider` say who to credit; every provider-written row sets them.
- **The metadata worker matches `MATCHING_AT_ONCE` (8) works at a time** (`metadata_worker.rs`), tier by tier, each after the first of its parent's, which warms the provider's per-season caches for its siblings. A rate limit stops new starts, never the matches under way. Matching starts while a scan runs: `WorkAdded` wakes the worker, which matches what `SCAN_SETTLE` (5 s) gathers; artwork and ratings wait for `ScanCompleted`'s sweep.
- **Provider tags land in one transaction** (`Storage::replace_provider_tags`): tags are found or created by (namespace, slug), and a writer that loses the race to create one reruns and finds it. Never create tags with `tag_by_slug` then `upsert_tag`: two works crediting the same new person would collide on `UNIQUE (namespace, slug)`.
- **`MetadataService` holds a per-work lock (`WorkLocks`) from the read it decides on to the write**, in `refresh`, `identify`, `auto_identify`, `pick_artwork` and `backfill_artwork`, so a sweep can't overwrite a match or pick an administrator just made.
- **Ratings are kept per source, never merged.** A payload's `ratings` and every ratings plugin's `fetch` answer land in `work_ratings`, one row per work and source, and an answer replaces only its own plugin's rows (`replace_work_ratings`), so a plugin that fails keeps what it had. `MetadataService::apply` asks every ratings plugin at once after each payload; the worker's ratings pass asks each about identified works it hasn't rated (`work_rating_checks`), and stops a plugin's pass on `RatingsFetch::Unavailable` rather than failing every work in turn.
- **TMDb and TheTVDB ship shared API keys** (`SHARED_API_KEY`), so metadata needs no setup. An operator's `api_key` secret overrides them.
- **Admin-set settings win over `config.toml` and the secret files.** The registry builds a plugin's config on every load (`config_for`), so a file-triggered sync keeps them, and `update_settings` reloads the plugin, a secret change included. Defaults are filled in by the host, so a guest reads one document.
- **A secret setting is still a `secrets_read` key**, the one audited list of what a plugin reads. Its value lives in `plugin_secret_settings`, which only `host-secrets.read` reads; GraphQL says whether one is set and never what.
- **Trust by default** for now: plugins in the search path load immediately, every capability use audit-logged.
- **Disabled means not loaded.** `[plugin.overrides.<id>] disabled` reaches `PluginRegistry::with_disabled`, which refuses the load, and the watcher treats the file as absent: no hook, task, event or link reaches it. It isn't a priority of `0`.
- **Artwork candidates and person photos go through plugins too.** `artworkCandidates` asks every image provider's `list-candidates`; clients only ever name the host's offer ids (`OFFER_TTL`), never a plugin's handle, and `fetch-candidate` fetches the pick.
- **Picked artwork survives refresh.** `setWorkArtwork` locks the kind's `*_IMAGE` work field, which `fetch_artwork` (and so `backfill_artwork`) skips like any locked field.
- **Person photos land on `ImageTarget::Tag`**, the person tag's `Primary`. After an apply, the crediting plugin's `image.fetch` is asked off the request path for the first `MAX_PHOTOS` billed without one, through the ids that payload gave; a failure never fails the apply. The tag's metadata keeps every provider's ids under `PERSON_IDS_KEY`, merged by `merge_tag_metadata`.
- **Downloaded subtitles are cache, never media.** `SubtitleService` writes them as `<id>.<ext>` under `cache.subtitle_dir`, never beside the file, with a `downloaded_subtitles` row that cascades with its media file. The sweep (`spawn_subtitle_sweeper`) removes rows unused for `cache.subtitle_keep_days` and files left without a row; serving or burning one in is a use.
- **`MediaFile.subtitle_tracks` is only the scanner's.** Every reader of tracks clients index (`subtitleTracks`, the session's deliveries and burn-in, the subtitle route) goes through `subtitle_tracks_with`, which appends downloads oldest first. `SubtitleTrack.downloaded` is `serde(skip)`, so a merged list written back loses them rather than storing them twice.
- **`downloadSubtitle` takes only what a recent search offered** for that media file (`OFFER_TTL`, an hour), and the record's language and flags come from that offer, not the client. A search asks every loaded subtitle plugin at once and keeps each answer, so one out of quota hides nothing; matches by hash rank first.
- **Pauses scrobble per change, not per heartbeat.** `ServerPlaybackSessions::heartbeat` keeps whether each session was last playing or paused and emits `PlaybackPaused`/`PlaybackResumed` only when that turns; a resume scrobbles as `started` with a position.
- **A background chain belongs to one user.** Each user a task's enqueues act for gets their own `more(cursor)` chain beside the unbound one, persisted with that binding, so a restart resumes it as them. Unlinking runs `cancel_user_tasks` before the plugin's `unlink` and the secrets' deletion. A `per_user` task's tick starts a chain, with the user's id as payload, for each user `plugin_linked_users` lists (anyone with a secret), except those whose chain was just cancelled, until they're seen unlinked or enqueue again.
- Args and returns are owned, serializable, and `Send` — they cross the WIT boundary. No `&dyn Trait`, no host-pinned lifetimes.
- Plugins may use any license; see [`docs/PLUGIN_LICENSING.md`](../docs/PLUGIN_LICENSING.md).

### Plugin ABI versioning

- The WIT in `noflex-plugin-wit/wit/` is canonical; each provider trait in `noflex-core/src/providers/` mirrors one hook (`background` is host plumbing and has no trait).
- Pre-1.0, the WIT, host runtime, SDK, every shipped plugin, and the fixture guests under `noflex-plugin-host/tests/fixtures/` move together in **one co-versioned change**: bump `noflex-plugin-wit`'s `VERSION`/`API_MINOR` and every manifest's `noflex_api_version`. No shims, no mixed host/guest versions. wasmtime and wit-bindgen bumps follow the same rule.
- Guests target `wasm32-wasip3` and import WASI 0.3 alone; the host links `wasmtime_wasi::p3` and nothing from 0.2. `wit/deps/` is the WASI 0.3 WIT the pinned `wasmtime-wasi` ships: replace it when wasmtime moves, or a guest's imports and std's disagree.
- **A host import finds its call through the store's `TaskGroupHook`** (`CallTable::hook`), which tracks the task group running; read it (`current_principal`) before the import's first `.await`.
- **A guest's `thread_local!` lives for one call**: wasip3 runs each export call on its own component-model thread. Instance state goes in a `static` (`noflex_plugin_sdk::Shared`, `OnceLock`, atomics); the concurrency fixture fails if it doesn't.
- getrandom 0.3 fails to compile for `wasm32-wasip3`; a plugin depending on it selects its `custom` backend (`noflex-embeddings/.cargo/config.toml`). xtask builds each plugin from its own directory so that file applies.
- From 1.0, the trait surface is semver-stable: add methods with default implementations; change a signature by shipping `FooProvider2`, deprecating the old trait, and removing it after two minor versions. Review the `cargo public-api` diff of `noflex-core` whenever a provider trait changes.

## Recipes

### Adding a storage backend

1. New crate `crates/noflex-storage-<engine>` depending on `noflex-storage` and the engine's client.
2. Implement `Storage` and `Transaction`; map engine errors to `StorageError` at the boundary.
3. Add migrations in the crate's `migrations/`.
4. Implement lexical, vector, and hybrid search with whatever the engine offers.
5. Add `tests/conformance.rs` running `noflex_storage::test_suite` — it must pass before merge.
6. Add a config variant in `noflex-server` so operators can select it.

### Adding a first-party plugin

1. New `cdylib` crate under `plugins/<name>/`, using the same `wit-bindgen` version and features as the existing plugins.
2. Write its manifest in `src/manifest.toml` (`plugin_id`, `hooks`, `capabilities`, ...) and embed it as the `noflex:manifest` section with `include_bytes!`. It's the only copy; xtask reads `plugin_id` from it.
3. Implement the WIT `Guest` traits; stub `background::run_task` if you register no tasks.
4. Test parsing against recorded fixtures — no network in tests.
5. `cargo xtask plugin-build <name>`, then `cargo xtask plugin-dev <name>` to hot-reload it into a running server.
6. The flake (`nix/plugins.nix`) finds it too: `nix build .#plugin-<id>` builds it, and the NixOS module loads it by default. Add its id to `offByDefault` in `nix/module.nix` if it does nothing useful until an operator sets it up.

See [`docs/PLUGINS.md`](../docs/PLUGINS.md) for hooks, host imports, and manifest fields.
