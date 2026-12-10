# NoFlex

_Your media, your server_

NoFlex is a self-hosted media server for movies, shows, music and photos, written from scratch in Rust.

**[noflex.dev](https://noflex.dev)** · [Get NoFlex](https://noflex.dev/download) · [Support](https://noflex.dev/support)

> NoFlex is pre-alpha and not ready to hold your library.

<p align="center">
  <img src="docs/images/web-home.webp" alt="The NoFlex web client's home screen, with a featured film, Continue watching and Recently added" width="72%">
  <img src="docs/images/phone-home.webp" alt="The NoFlex Flutter app's home screen at phone width" width="26.5%">
</p>
<p align="center"><sub>The web client, and the Flutter app at phone width. The library is <a href="https://studio.blender.org/films/">Blender Studio's open movies</a> (CC BY).</sub></p>

## Features

### Ready before you press play

- **Smart transcoding.** The server works out what each person will watch next (the next episodes, what they left unfinished, what they marked, what they'll likely pick) and prepares a version for each of their devices while the host is quiet. It stays under a CPU cap and a storage budget, and pauses the moment anyone presses play.
- **Smart Downloads.** The app keeps the titles the server ranks highest within the space you give it, on Wi-Fi only if you like, and finishes in the background on Android and iOS.
- **AV1 first.** Encodes use AV1 for any device that decodes it, then HEVC, then H.264, with hardware encoding through VAAPI, NVENC, Quick Sync and AMF; VideoToolbox and Media Foundation are untested on real hardware. NoFlex's own ffmpeg build brings AV1 NVENC to Nvidia drivers from 520.56.
- **Every app says how a title is playing**, and when it transcodes, exactly why. The Flutter app measures which codecs its device decodes in hardware instead of trusting a profile.

### Better with friends

- **Linked servers.** Add a friend's server and browse, search, stream and download from it beside your own. Your app talks to each server directly; the servers never talk to each other, and nothing passes through us.
- **Watch state that follows you.** NoFlex clients carry what you've watched between servers, so what you finish on a friend's is marked watched on yours.
- **Watch together.** Open a room, share the link, and play, pause and seek in sync.

### Smart and private

- **Search for what it's about.** Every synopsis is embedded with EmbeddingGemma on your own server, on CPU, GPU or NPU, and search blends meaning with exact words: "the one where a girl raises a dragon" finds Sintel.
- **Recommendations without a cloud,** from what you watched lately, with near-duplicates kept apart.
- **Self-hosted end to end.** No accounts with us, no relay, and no cloud inference unless you configure it. Media never leaves your network unless you send it.

### Sandboxed plugins

- **Every integration is a WebAssembly plugin**, first-party ones included: TMDb, TheTVDB, MusicBrainz, Wikipedia, LRCLIB, OMDb, OpenSubtitles, OpenID Connect, Trakt, webhooks and local embeddings.
- **Capability-gated and audit-logged.** A plugin declares what it needs up front, reaches only the hosts it names, never touches the database, and has every call logged. Plugins may use any license.

### And the rest

- **Bring your library as it is.** Tidy layouts like `Breaking Bad (2008)/Season 01/Breaking Bad - s01e01 - Pilot.mkv` and `Inception (2010) {edition-Director's Cut}.mkv` work, and so do release names like `Inception.2010.1080p.BluRay.x264-SPARKS.mkv`, season folders in a dozen languages or like `Game of Thrones Season 1 (1080p Tigole)`, and one show split across `Season 01 (1080p)` and `Season 01 (4K)`. Local artwork, sidecar subtitles and multi-part films are read as they are.
- **Every screen:** a web client built into the server, one Flutter app for phones, tablets, foldables and desktops, and one [Svelte TV app](sveltetv/) with sideload previews for Android TV, compatible Fire OS devices, LG webOS and Samsung Tizen. [noflex.dev](https://noflex.dev/#apps) lists where each app stands.
- **NoFlex Connect:** send a title to the TV and steer it from your phone, plus AirPlay and Google Cast from the browser (Cast is untested on real devices).
- **Shared devices:** "Who's watching?" profiles, PINs enforced by the server, and QR-code sign-in on TVs.
- **HDR10, HDR10+, HLG and Dolby Vision,** tone-mapped on the GPU where a screen can't show them.
- **Skip intros, recaps and credits,** found from the audio a show's episodes share, from chapter titles, and from credits on screen; skipped with one button or automatically, and correctable by hand. Up Next waits for a scene after the credits.
- **Subtitles and audio tracks** that transcode only when they must, trickplay thumbnails, and chapters.
- **Parental controls:** allowed ratings, per-library access, and bitrate limits for each person.
- **Collections, playlists, invites,** OpenID Connect sign-in on the web (the apps and TVs sign in with a code you approve there), and API keys.
- **A status page:** live CPU, memory and network, who's streaming and why it transcodes, and what's been played.
- **Music:** gapless playback leveled by loudness, sweet fades between tracks, an equalizer, timed lyrics, radios and mixes picked by how tracks sound, offline downloads on the web and in the app, Android Auto, and an OpenSubsonic API for Subsonic apps (sign in with an API key).
- **Photos,** browsed beside your films.

## Layout and tech stack

- **Backend: Rust.** One Cargo workspace in `backend/` holds the server, scanner, transcoder, storage and plugin runtime.
- **API: GraphQL, code-first.** The schema is authored in Rust with `async-graphql`, and the Rust domain type is the GraphQL type. It's the only client surface: no REST layer, no compatibility shims. Subscriptions use the same endpoint over WebSocket.
- **Plugins: WebAssembly components** in Wasmtime: metadata and artwork providers, external login, scrobblers, notifications, subtitles and embeddings. They reach the network and host only through narrow imports, and first-party plugins use the same boundary.
- **Web: SvelteKit.** `web/` is a Svelte 5 client using Houdini for GraphQL, embedded into the server binary and served from the same origin. `site/` is [noflex.dev](https://noflex.dev), prerendered.
- **Apps: Flutter.** `flutter/` is one app for Android, iOS, macOS, Windows and Linux, from phones to foldables to desktop windows. It plays through libmpv, preferring what the device decodes in hardware.
- **TVs: Svelte TV.** [`sveltetv/`](sveltetv/) is built for a remote and drawn on the GPU rather than the DOM. It builds an Android APK, an LG webOS `.ipk`, a Samsung Tizen `.wgt` and a browser build for development. Android plays through Media3 under the interface. See the [TV target list](sveltetv/README.md) for device and packaging requirements.
- **Storage: Turso**, an in-process, SQLite-compatible engine, behind a backend-agnostic `Storage` trait. Another engine is a crate that passes the shared conformance suite.
- **Nix.** One flake provides the dev shell, the packages, CI checks and a hardened NixOS module.

## Getting started

```bash
nix develop
just demo up   # a throwaway server with Blender's open movies, at http://127.0.0.1:28793
just           # every other command
```

[`docs/GETTING_STARTED.md`](docs/GETTING_STARTED.md) covers the rest.

## Known issues

- **The Linux desktop app's animation and scrolling lag in large or scaled windows.** The cause is GTK's per-frame CPU repaint in Flutter's Linux embedder ([flutter/flutter#191245](https://github.com/flutter/flutter/issues/191245)). Launching with `GDK_GL=always` or `GDK_BACKEND=x11` may help; the app sets neither.

## Documentation

- [noflex.dev](https://noflex.dev): what NoFlex does and where each app stands, with the [privacy policy](https://noflex.dev/privacy) and [terms](https://noflex.dev/terms).
- [`docs/GETTING_STARTED.md`](docs/GETTING_STARTED.md): build, run and test from source.
- [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md): every server setting, in TOML and environment variables.
- [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md): installing in a container, from a .deb or .rpm, on Windows or NixOS; remote access, backups, hardware transcoding.
- [`docs/PACKAGING.md`](docs/PACKAGING.md): release bundles, client builds, and NoFlex's own ffmpeg.
- [`docs/PLUGINS.md`](docs/PLUGINS.md): the plugin model, and how to write a plugin.
- [`docs/INTEGRATIONS.md`](docs/INTEGRATIONS.md): discovery and requests (Sonarr, Radarr, Seerr), problem reports, skip markers (TheIntroDB), book and audiobook metadata, and Subsonic music apps.
- [`docs/PLUGIN_LICENSING.md`](docs/PLUGIN_LICENSING.md): how the AGPL applies to plugins.
- [`docs/GIT_WORKTREES.md`](docs/GIT_WORKTREES.md): working in several checkouts at once.
- [`CONTRIBUTING.md`](CONTRIBUTING.md): how changes land.
- [`SECURITY.md`](SECURITY.md): reporting a vulnerability.

## License

[AGPL-3.0-only](LICENSE). Contributions come in under a [Contributor License Agreement](CLA.md); [`CONTRIBUTING.md`](CONTRIBUTING.md#licensing-and-the-cla) says why. Plugins may use any license; see [`docs/PLUGIN_LICENSING.md`](docs/PLUGIN_LICENSING.md).
