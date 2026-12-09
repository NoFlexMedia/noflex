# noflex-transcoder

The ffmpeg subprocess manager: playback decisions, HLS planning, hardware detection, and the argv for every transcode. The server's session routes and quality ladder are in [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#streaming-sessions).

## On-demand transcoding

- **A video encode with a known length is on demand** (`src/segmented.rs`): its media playlists are whole VOD playlists on a 4 s grid, and a segment is encoded when a player asks for it. So `startPositionMs` is `0` and the player seeks itself. A copied video stream stays linear: one ffmpeg from the offset, with its own growing playlist.
- **A run at an offset starts its stream at `start_secs` exactly**, so a linear session's `startPositionMs` is the stream's zero: `-copypriorss 0` drops copied packets from before it, where ffmpeg's seek lands. The server snaps a copy's offset back to a keyframe (`noflex_scanner::ffprobe::keyframe_at_or_before`) so its picture starts at once.
- **Runs splice because their timestamps agree**: source time plus `PTS_PAD_SECS`, which gives every run the same init segment. Don't use `-copyts`, which misplaces streams of a source that doesn't start at zero; audio is re-encoded in runs (`audio_for_runs`), as copied audio ignores the input seek.

## Audio

- **`dialogue_boost_filter` (`src/ffmpeg_argv.rs`) is the one definition of dialogue boost.** Clients that shape sound themselves mirror its numbers, and the server applies it for those that can't; change it and every client's port together.

## Dolby Vision
## Inputs

- **Every argv names its input's protocols** (`TranscodeInput`): `file` for a library file. A `Lent` file (a photo's video, sealed on disk) is read over `http,tcp` only, as the demuxers it names (`-format_whitelist`), and its lender's proxy and secret go in ffmpeg's environment (`TranscodeInput::apply_env`), never its arguments. Its container's metadata and chapters never reach the output (`-map_metadata -1`), as they say where it was taken.


- **A copy keeps Dolby Vision only for a client that presents it**, with `-strict unofficial`, without which ffmpeg silently drops the `dvcC` box. For any other client the RPUs are stripped (`dovi_rpu=strip=1`), so a Dolby Vision decoder on the other end can't misfire. The copy plan's `source` range tells the two apart.
- **Profile 7 is `DOVI_WITH_EL`, and goes out over HLS as its HDR10 base**, stripped: `dvh1.07` isn't a valid HLS codec, and the pinned ffmpeg can't convert 7 to 8.1.
- Profile 10 (AV1) isn't recognised from probes, so those files play as their base layer.

## Audio delivery

- **Gapless numbers are the delivered codec's, counted from its first packet** (`src/audio.rs`, `Gapless`): Opus pre-skip, AAC priming, MP3 delay, whatever a container's edit list or header also says. A copy keeps the source's, read from its probe (`AudioTiming`, `iTunSMPB`); an encode's length is the source's at the new rate, rounded up as swr flushes. `tests/it/audio_delivery.rs` in the server checks them against ffprobe; change both together.
- **Fragmented MP4 is written with `delay_moov`**, or its edit list can't skip the priming.

## Hardware

- **The GPU does only what it proved.** Decode on it only what `hwdecode::probe` proved at startup, as ffmpeg fails outright on AV1 it can't decode; a run that fails while leaning on the GPU runs again on the CPU (`fall_back_to_cpu`).
- **A VAAPI encode keeps the picture on VAAPI surfaces** (`on_vaapi_surfaces`), tone-mapping HDR with OpenCL where it can (`VaapiTonemap`). Don't route it through libplacebo: VAAPI–Vulkan interop loses the device on Intel Arc.
- **One ffmpeg everywhere:** the dev shell, the Nix package and every bundle run the ffmpeg-builds release `packaging/ffmpeg/prebuilt.lock` pins, so tests see what ships. An encoder or filter the transcoder starts using goes into `packaging/ffmpeg/ffmpeg.toml`'s lists and into ffmpeg-builds' own ([`packaging/AGENTS.md`](../../../packaging/AGENTS.md#ffmpeg)).
