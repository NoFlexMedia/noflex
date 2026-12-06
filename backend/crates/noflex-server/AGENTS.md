# noflex-server

The `noflex` binary: config, wiring, HTTP routes, and the background workers. Segment detection's worker is covered in [`../noflex-segments/AGENTS.md`](../noflex-segments/AGENTS.md).

## Storage folders and restarts

- **Storage folders are edited in the user-tier config file** (`src/storage_locations.rs`, with `toml_edit` so comments survive). Never write the system-tier file.
- **A new data folder is filled at start, never by the mutation** (`relocate_data`, before every `run`), so a server can't come up on an empty folder while its data sits in the old one.
- **`restartServer` is `Exit::Reload`**: `run` starts again in process with the config files reread.

## Streaming sessions

- **`adaptive` makes the master playlist a ladder**, best first (`src/stream.rs`, `ladder_steps`). `PlaybackSession.qualities` is that ladder; pinning a quality is asking again with its `bitrateBps` as `maxBitrateBps`. Leaving the original is a new session.

## Images and frame grabs

- **Artwork is JPEG, never AVIF**: tvOS's renderer, pre-2022 Tizen and webOS, and Cast can't decode AVIF. A resize keeps its source's format (`src/images.rs`).
- **Every JPEG the server writes is jpegli's encoder, through zenjpeg** (`noflex_core::jpeg::encode_rgb`). [`docs/IMAGE_ENCODING.md`](../../../docs/IMAGE_ENCODING.md) has the measurements behind the encoder, the quality and the AVIF decision; rerun its comparison before changing any of them.
- **ffmpeg never writes a JPEG.** A grab ends its filter chain with `subprocess::TO_RGB` and writes a PPM to stdout (`FRAME_TO_STDOUT`), and the server encodes it.
- **Background ffmpeg goes through `subprocess::background_command`** (niceness 10) and decodes keyframes only (`keyframe_output`).

## Optimized versions

- **Removing an optimized version doesn't stop the planner wanting it**: it's remade while a mark or a prediction wants it. Unwanted copies are swept, not just evicted (`src/optimize_worker.rs`).

## Erasure

- **Deleting an account is one serial transaction** (`Storage::delete_account`): the user row, sessions and API keys go before the mutation answers. What can't cascade (the activity log, files on disk) waits in `account_purges` for `PurgeWorker` (`src/erasure.rs`).
- **The last administrator's account goes only with the server** (`eraseServer`). The erasure runs at the next in-process start, before anything else opens; `ResetGuard` refuses everything but `serverInfo` until then.
- What `erase_all_data` keeps is in [`../noflex-storage-turso/AGENTS.md`](../noflex-storage-turso/AGENTS.md).
