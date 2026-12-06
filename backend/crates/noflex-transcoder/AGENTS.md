# noflex-transcoder

The ffmpeg subprocess manager: playback decisions, HLS planning, hardware detection, and the argv for every transcode. The server's session routes and quality ladder are in [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#streaming-sessions).

## On-demand transcoding

- **A video encode with a known length is on demand** (`src/segmented.rs`): its media playlists are whole VOD playlists on a 4 s grid, and a segment is encoded when a player asks for it. So `startPositionMs` is `0` and the player seeks itself. A copied video stream and live TV stay linear: one ffmpeg from the offset, with its own growing playlist.
- **Runs splice because their timestamps agree**: source time plus `PTS_PAD_SECS`, which gives every run the same init segment. Don't use `-copyts`, which misplaces streams of a source that doesn't start at zero; audio is re-encoded in runs (`audio_for_runs`), as copied audio ignores the input seek.

## Hardware

- **The GPU does only what it proved.** Decode on it only what `hwdecode::probe` proved at startup, as ffmpeg fails outright on AV1 it can't decode; a run that fails while leaning on the GPU runs again on the CPU (`fall_back_to_cpu`).
- **A VAAPI encode keeps the picture on VAAPI surfaces** (`on_vaapi_surfaces`), tone-mapping HDR with OpenCL where it can (`VaapiTonemap`). Don't route it through libplacebo: VAAPI–Vulkan interop loses the device on Intel Arc.
- **One ffmpeg everywhere:** the dev shell, the Nix package and every bundle run the ffmpeg-builds release `packaging/ffmpeg/prebuilt.lock` pins, so tests see what ships. An encoder or filter the transcoder starts using goes into `packaging/ffmpeg/ffmpeg.toml`'s lists and into ffmpeg-builds' own ([`packaging/AGENTS.md`](../../../packaging/AGENTS.md#ffmpeg)).
