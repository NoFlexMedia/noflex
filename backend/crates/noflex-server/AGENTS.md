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

## Photos

- **Nothing a user uploads is on disk in the clear**, temporary files included. Everything under `photos.dir` is sealed with `noflex-crypto`: an upload is sealed as its bytes arrive (`src/photos/routes.rs`) and verified against its declared SHA-256 by reading the sealed file back (`Ingest::land`).
- **A file's key is derived from its media file's id.** A sealed file can move or be renamed, but never take another id; an upload's id is the media file it becomes, so landing is a rename.
- **`photos.key` is made the first time a library needs a key, and its loss is fatal.** `PhotoKeys::open` refuses to start when the file is gone and anything depends on it (`photos_key_in_use`: a wrapped library data key, or a Locked Folder, whose passphrase it peppers), rather than make a new key and orphan every photo.
- **Photo bytes are never kept fresh** (`routes::Keep`): a locked asset's are `no-store`; everything else, a public link's included, is `private, no-cache` with an `ETag` hashed from the sealed file's path, so a client shows a kept copy only after asking again, and the request is authorized afresh before `304`. Taking back a share or deleting a link stops kept copies being shown (it can't recall bytes already saved).
- Photo byte routes take `photo:{work}` and `photo-upload:{id}` media tokens. An upload's URL lasts a week so a phone can finish it in the background; `HEAD` reports `Upload-Offset`, a whole number of sealed segments, and a `PUT` with `Content-Range` carries on from there, skipping bytes it already has.
- **A photo's pictures are made in the background** (`src/photos/derive.rs`, woken by each landing): a 2048 px preview, a 640 px thumbnail from it, and a ThumbHash, each sealed as AVIF and as a zenjpeg JPEG. JPEG, PNG and WebP decode in process, and so does the JPEG a RAW carries of itself (`noflex_photos::raw_preview`), turned as the RAW is; everything else goes to ffmpeg as its stdin, a memfd on Linux read through the `fd` protocol (a pipe elsewhere), so the plaintext never touches disk. A still nothing can read is marked and not tried again. ffmpeg's scale only ever shrinks. A video's pictures are a frame of it.
- **ffmpeg reads an upload only as the container its bytes say it is.** Every input of a user's bytes goes through `encode::still_input` or `encode::video_input`, which name the demuxer and the protocols, so a file can't be a concat script or playlist that reads other files (another user's memfd, say). `Ingest::land` refuses, with 415, an upload whose first bytes aren't a container of its name's kind (`noflex_photos::formats::Container`).
- **Thumbnails are always made ahead; previews only when the library asks and its owner's policy allows**, and otherwise on the first request (`Pictures::on_demand`), then kept sealed. Picture routes answer AVIF when `Accept` names `image/avif`, JPEG otherwise, with `Vary: Accept`.
- **ffmpeg reads a sealed video from the loopback listener** (`src/photos/loopback.rs`): a file is lent at `http://127.0.0.1:{port}/{lease}` with byte ranges for as long as its `Lease` lives. Its secret never goes in an argument, which any local user can read: `Lease::hand_to` makes the listener ffmpeg's `http_proxy`, in its environment, with the secret as the proxy's credentials. Every command reading a lease is handed it. Stills go through memfds both ways, since the AVIF muxer refuses an output it can't seek.
- **Optimized copies are made by the pinned ffmpeg, not libavif in process**: its start-up is 10 ms against about 1 s per 12 MP photo, and an in-process SVT-AV1 would need libavif and SVT-AV1 built with CMake and NASM for every release target, Windows' MSVC build included. Settings and measurements are in [`docs/IMAGE_ENCODING.md`](../../../docs/IMAGE_ENCODING.md#optimized-photos). Without memfds (macOS, Windows) nothing is AVIF: stills keep JPEG pictures and their originals.
- **A RAW is never optimized**: ffmpeg would read only the thumbnail in front of its sensor data, and the copy would pass the shape check and replace it. It stays as sent, whatever the library keeps.
- **An original is discarded only after its copy is decoded whole at the size it was made** (`src/photos/optimize.rs`), once `original_discard_at` passes. A copy that comes out no smaller than its upload is thrown away, which keeps the upload for good. The store checks again, in a serial transaction, that the asset is still optimized and due. The grace period is `photos.original_grace_days` from landing; a library may shorten it, never lengthen it.
- **Every file a photo has made from it lives under `<library>/derived/` named `{work}-…`**, so `Ingest::remove_made` clears an asset taken into another (a Live Photo's clip, a RAW that arrived first), except the optimized copies that moved with it: a part whose original the storage saver discarded is only its copy, and the copy keeps its path.
- **Every motion clip gets an AV1 copy for browsers**, whatever the photo is kept as: a Live Photo's uploaded clip and one cut out of a motion photo alike, as phones write HEVC. `motion` serves the copy once it's made. A cut clip's copy is kept whatever its size, since it replaces nothing, and cutting a clip queues its asset for copies again (`record_photo_derivation`).
- **The optimizer waits while the deriver is busy** (`Deriver::busy`), so a fresh upload's thumbnail never queues behind the backlog of copies. Both admit each asset through the pressure gate.
- **A locked photo's pictures and copies are made, and its original discarded, only while its Locked Folder is open** (`Ingest::work_key`, the store's `open_locked`); until then it waits. Whatever was made for an asset that moved in or out meanwhile is deleted, not recorded.
- Erasing the server removes `photos.key`, and from `photos.dir` only `.uploads`, `.imports` and folders named by a library id.
- **A public link's pictures have their own route** (`src/photos/shared.rs`, `/photos/shared/{link}/{work}/{thumb|preview|download}`), outside auth: it takes only a media token signed for that link (`shared_photo_token_target`) and reads the link again on every request, so deleting or expiring it stops its URLs at once. It serves only pictures made from pixels, never an original or an optimized copy, so no EXIF place leaves with them, as AVIF or JPEG by `Accept` (a download is JPEG); videos aren't served until their pictures are made.
- **Expired trash is purged hourly by `TrashSweeper`** (`src/photos/trash.rs`); the purge queues the sealed files in `photo_file_removals` for `PhotoVault::remove_orphaned_files`, like any other removal.
- **An edit is a recipe; the original is never touched.** `EditRenderer` (`src/photos/edit.rs`, woken through `PhotoEditWake`) renders a still's recipe full size, from the original or once it's discarded from its optimized copy, as the work's one `Edited` edition. Its thumbnail and preview are the `EditedThumb` and `EditedPreview` derivatives, AVIF and JPEG like the rest, and each render's files get names of their own (`{work}-edited-{rendition}…`) so a newer one never writes over the one shown. The store queues what a revert or a newer render leaves in `photo_file_removals`.
- **An edit's full picture carries its photo's EXIF** (`Embedded::exif_into_jpeg`): orientation set to 1, as its pixels are turned, and the EXIF thumbnail unlinked, as it shows the photo unedited. XMP and the colour profile stay behind. Its thumbnail and preview carry nothing, as public links serve them.
- **The recipe's math is written once**, in `edit.rs`'s module docs; the web editor's shader (`web/src/lib/photos/edit/render.ts`) follows it, and `renders_the_golden_recipe` pins it against `tests/fixtures/photo-edit-golden.png`. Change all three together.
- A video's edit is a trim, applied by the player. `trimmed/{revision}` (`src/photos/trim.rs`) cuts it with ffmpeg's stream copy, so at keyframes, from the video lent on the loopback listener.

### Locked Folder, zips and imports

- **A Locked Folder key lives only in `Unlocks`** (`src/photos/unlocks.rs`), per session, for `UNLOCK_TTL`; it's never written anywhere. Anything reading a locked asset's bytes takes its key from `Ingest::asset_key` with the request's own user and session, never `any_key`, which is for the deriver alone.
- **Every passphrase stretch runs through `noflex_auth::run_password_work`**, sharing sign-ins' cap on Argon2 jobs, and an unlock attempt counts against its library from the moment it starts (`PhotoVault::begin_attempt`), so guesses sent at once meet the limit too. Resetting the folder asks for the account password.
- **A file is never sealed again in place, and no path is written twice.** Moving an asset in or out of the Locked Folder writes each of its files under the other key at a path of its own (`moved_path`: a fresh mark each move, ending `.locked` inside), and `move_photo_asset` swaps the paths and queues the old ones in `photo_file_removals` in one transaction; `PhotoVault::remove_orphaned_files` deletes them. A move that loses a race removes only its own copies, and a queued removal never takes a file a later move wrote. `Ingest::derived` names a new file each call too, and replacing a recorded picture queues the old one. Removing a sealed file goes through that queue, so a crash never strands one under a key nobody should hold.
- **Whatever records sealed files says which key they're under** (`SealedUnder`, from `ingest::sealed_under`): a move, a derivation, an on-demand preview, an optimized copy and an edit's render. The store refuses it in the recording transaction unless the asset's files are still under that key, a Locked Folder's named by its check value (`SecretKey::check_value`, kept as `photo_locked_folders.key_check`), so nothing is recorded under a key the asset left or a reset retired. On refusal the worker removes what it wrote.
- Derivative paths are the stored `photo_derivatives.path`; never recompute one from `Ingest::derived` to read it.
- **Zips stream** (`src/photos/zip.rs`): stored entries with data descriptors, ZIP64 only where a field overflows. Never collect a zip in memory; test changes against the `zip` crate with `always_zip64`.
- **A zip's `Content-Length` is worked out before it's written** (`zip_len`, from each entry's name and sealed plaintext length), so a change to the layout changes `layout_len` with it; a file that reads short or long ends the stream with an error. An edited photo adds its edit as `name (edited).jpg`.
- **Imports land through `Ingest::land`**, as uploads do: sealed to `.uploads` while hashed, then `begin_photo_upload` for dedupe and quota. A Takeout's archives are all opened before pairing, as Takeout splits folders across them. An attached folder is walked without following links and opened through `RootCapability`, and never written.
- **A Takeout still receiving its archives holds their declared size against the quota**, a library has one receiving at a time, and `give_up_on_stale_imports` fails one and removes its archives once their week-long URLs have run out. Each entry is sealed only up to the room the library has left, so an archive that inflates can't fill the disk first.
- Every import reports through the `PhotoImports` background task with counts only: never `working_on` a photo, as administrators see the task. It waits at the pressure gate before each file.

### Photo analysis

- **Every model fills a slot and names the model in it** (`src/photos/analysis.rs`): `semantic`, `faces`, `pets`, `ocr`, `labels`, `places`, `hash`. A slot's model is its pinned dirs' names (`yunet+kprpe-vitb-dfa`), and a photo is analysed in a slot until `photo_analysis` names that model, so a new pin reanalyses that slot alone. Bump `LABEL_RULES` when label heuristics change; the gazetteer's model is its contents' hash.
- **Models are read from `plugin.assets_dir`**, laid out as `cargo xtask model-fetch` does; a slot whose files are missing waits until they're there. Nothing is downloaded at run time.
- **The worker reads the sealed preview through `Ingest`**, as the byte routes do, and decodes it in memory: upright, 2048 px, and never on disk in the clear. Places need no pixels.
- Newest uploads first, one photo at a time at the background gate. On a desktop CPU (8 threads) a photo takes 0.5–1.7 s with every model: about a day per 100,000 photos, which is why it yields.
- **`serverActivity` never names a photo**: the sweep reports counts only.
- `People` (`src/photos/people.rs`) puts new faces and pets with their nearest cluster after each batch and reruns DBSCAN when the queue drains and hourly. Its thresholds were measured on a test set (KP-RPE: 0.37–0.84 within a person, under 0.2 between people); retune them with the `analyse` example when a face or pet pin changes.
- **The map is served from this server** (`src/photos/map.rs`): `/photos/map/{*path}` answers any signed-in user from `cache_dir/maptiles`, or asks the `map-tiles` plugin once and keeps the answer as long as it says, trimmed to 2 GB. Clients never reach the map's host; `photoMap` is null without a map plugin or while it's off.
- **Analysis reads the JPEG preview when one was kept**, otherwise the photo decoded as the deriver decodes it (`Pictures::upright`), under `Ingest::work_key`.

## Erasure

- **Deleting an account is one serial transaction** (`Storage::delete_account`): the user row, sessions and API keys go before the mutation answers. What can't cascade (the activity log, files on disk) waits in `account_purges` for `PurgeWorker` (`src/erasure.rs`).
- **The last administrator's account goes only with the server** (`eraseServer`). The erasure runs at the next in-process start, before anything else opens; `ResetGuard` refuses everything but `serverInfo` until then.
- What `erase_all_data` keeps is in [`../noflex-storage-turso/AGENTS.md`](../noflex-storage-turso/AGENTS.md).
