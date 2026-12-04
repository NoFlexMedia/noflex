# noflex-server

The `noflex` binary: config, wiring, HTTP routes, and the background workers. Segment detection's worker is covered in [`../noflex-segments/AGENTS.md`](../noflex-segments/AGENTS.md).

## Storage folders and restarts

- **Storage folders are edited in the user-tier config file** (`src/storage_locations.rs`, with `toml_edit` so comments survive). A key the environment sets, or any key when that file can't be written (NixOS), is locked with a reason saying where to change it. Never write the system-tier file.
- **A new data folder is filled at start, never by the mutation.** `setStorageFolder(DATA)` leaves `.noflex-move-from` naming the old folder, and `relocate_data` runs before every `run`, however the process was restarted, so a server can't come up on an empty folder while its data sits in the old one. It renames entries when one filesystem holds both; when a rename fails, it undoes the renames and copies everything before removing anything. On failure the old folder stays whole, the server runs from it, and `StorageSettings.lastError` says why.
- **`restartServer` is `Exit::Reload`**: the serve loop reads the config files again and starts `run` in process. Logging isn't set up again, so `log.*` still needs a real restart.

## Streaming sessions

- **`adaptive` makes the master playlist a ladder**, best first (`src/stream.rs`): `ladder_steps` takes the encode's rung, then each smaller 16:9 frame on its own rung, rated by area. `PlaybackSession.qualities` is that ladder for any route, and pinning a quality is asking again with its `bitrateBps` as `maxBitrateBps`, which `within` lands on exactly. The original still plays when the client can play it; leaving it is a new session.
- **Pauses scrobble per change, not per heartbeat.** `ServerPlaybackSessions::heartbeat` keeps whether each session was last playing or paused and emits `PlaybackPaused`/`PlaybackResumed` only when that turns; a resume scrobbles as `started` with a position.

## Images and frame grabs

- **Artwork is JPEG, never AVIF**: every TV has to show it, and tvOS's renderer, pre-2022 Tizen and webOS, and Cast can't decode AVIF. A resize keeps its source's format (`src/images.rs`); originals are served untouched.
- **Every JPEG the server writes is jpegli's encoder, through zenjpeg** (`noflex_core::jpeg::encode_rgb`): resizes at `JPEG_QUALITY` 80, movie art, profile pictures, episode thumbnails and trickplay sheets. [`docs/IMAGE_ENCODING.md`](../../../docs/IMAGE_ENCODING.md) has the measurements behind the encoder, the quality and the AVIF decision; rerun its comparison before changing any of them. The `jpegli` crate's C++ build breaks `cargo zigbuild`'s link.
- **ffmpeg never writes a JPEG.** A grab ends its filter chain with `subprocess::TO_RGB` and writes a PPM to stdout (`FRAME_TO_STDOUT`), which `frame`/`frame_jpeg` read. ffmpeg's `mjpeg` stores BT.709 YUV that decoders read as BT.601, and `TO_RGB`'s `full_chroma_int` is worth 7–10 SSIMULACRA2 points.
- Frames of HDR (PQ or HLG) sources are tone-mapped to SDR as they're scaled (`subprocess::sdr_scale`; movie art has its own `frame_filter`), or they come out grey and washed out.
- **Background ffmpeg decodes keyframes only and yields** (`-skip_frame nokey`, `subprocess::background_command` at niceness 10). `-discard nokey` doesn't skip decoding: a trickplay sheet of 4K AV1 took 1,650 s of CPU with it and 7 s with `-skip_frame` and VAAPI decode.
- **Some encodes flag no keyframe at all**, so `subprocess::keyframe_output` decodes every frame when keyframes alone wrote nothing. Otherwise ffmpeg opens its encoder at EOF on the stream's defaults, and a JPEG fails as `Non full-range YUV is non-standard`.

## Optimized versions

- **Removing an optimized version doesn't stop the planner wanting it.** It's remade if a mark or a prediction still wants it; the admin dialog shows who, and takes back marks. `enqueue_optimized_version` refreshes `plan_json` on every plan, so `targets` says who it's for now.
- Read counts through `optimized_version_stats`; `list_optimized_versions` carries every row's index and probe.
- **Unwanted copies are swept up, not just evicted** (`src/optimize_worker.rs`). A finished copy no plan has wanted for `SWEEP_AFTER` (a day, from `unwanted_since`) and nobody has played in that time goes at the next plan, whatever room is left. Being planned clears the clock, so a flickering prediction doesn't remake a title.
- **A deleted account's devices leave the plan** when the planner is woken: jobs planned for them alone drop at once, and their finished copies are swept as any unwanted copy is.

## Erasure

- **Deleting an account is one serial transaction** (`Storage::delete_account`, behind `deleteAccount` and `deleteUser`). The user row, and every session and API key with it, goes before the mutation answers. What can't cascade waits in `account_purges` for `PurgeWorker` (`src/erasure.rs`), which runs when woken and at every start: `activity_log` rows, whose actor and subject are free text (rows about the user go; rows where they only acted lose the actor), and their export copies and recordings on disk.
- **The last administrator's account goes only with the server**, through `eraseServer` (otherwise `LAST_ADMINISTRATOR`). `request_server_reset` revokes every session, key, device code and invite, and `ResetGuard` refuses everything but `serverInfo` (`SERVER_RESETTING`). Then `main` restarts `run` in process, and a start with a `server_reset` row erases before anything else opens: `erase_all_data`, then `ResetPaths`, then the row. A server with no users is first-run setup.
- On disk an erasure empties the caches, downloads and recordings whole, removes only `version_file` names from optimized-version folders, and deletes `jwt.key`. What `erase_all_data` keeps is in [`../noflex-storage-turso/AGENTS.md`](../noflex-storage-turso/AGENTS.md).
