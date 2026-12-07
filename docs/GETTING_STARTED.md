# Getting Started

How to build, run and test NoFlex from source.

## Dev environment

The Nix flake is the only supported toolchain. It pins Rust (from `backend/rust-toolchain.toml`), nightly `rustfmt`, Node.js, ffmpeg, SQLite, the `wasm32-wasip3` target and WASM tools, the cargo extensions CI uses, and Flutter with an Android SDK.

```sh
nix develop                  # everything, including several gigabytes of Android SDK
nix develop .#no-flutter     # everything but Flutter and the Android SDK
nix develop .#flutter-only   # the Flutter app
```

- Under direnv, the committed `.envrc` loads the default shell; set `export NOFLEX_SHELL=no-flutter` in `.envrc.local` to pick another.
- CI uses two smaller shells without the emulator and its system images: `flutter-check` for analysis and tests, `flutter-android` for building APKs.
- The shell routes `rustc` through `sccache`. [`GIT_WORKTREES.md`](GIT_WORKTREES.md) makes several worktrees share one cache.
- Commands are [`just`](https://just.systems) recipes: `just` lists them all, `just <group>` one group.

## Try the sample library

`just demo up` runs a server on throwaway data at `http://127.0.0.1:28793`. It downloads Blender's open movies once (about 2 GB, resumable), builds everything, and gets real metadata from TMDb and TheTVDB. Sign in as `admin` with the password `noflex-demo-pass`.

For multi-server features, start more servers:

```sh
just demo up --servers 3   # on :28793, :28794 and :28795
```

Each server has a share of the films, and Sintel is on all of them. Every server's admin is linked to the others, so a client signed in to one sees them all.

Clients connect to linked servers directly, so a client on another machine needs links it can reach:

```sh
just demo up --servers 2 --bind 0.0.0.0 --advertise 10.0.2.2       # an Android emulator
just demo up --servers 2 --bind 0.0.0.0 --advertise 192.168.1.20   # a phone on your network
```

The password is public: bind beyond loopback only on a network you trust.

Running `just demo up` again checks for rebuilds and restarts the servers. Pass `--no-build` to restart with the server, plugins, and model already built or fetched by a previous `up`. The demo keeps its data unless its server configuration changes. `just demo` lists `status`, `logs`, `down`, `reset`, and `clean`, which deletes the films too. Demo data lives under `.cache/`.

## Run the server

```sh
just server run   # your real data directory, at http://127.0.0.1:28793
```

The first visit creates the admin account, then a library. Local development needs no config file; [`CONFIGURATION.md`](CONFIGURATION.md) lists every key. Semantic search and Photos' analysis download their models into `data_dir/models/` the first time they're needed. To share one copy between servers, `just server model-fetch <dir>` downloads them all, then set `plugin.assets_dir` to `<dir>`.

## Run the web client

The server embeds a built client. For hot reload, run Vite beside the server:

```sh
just web install
just web dev     # http://localhost:5173, proxying the API to :28793
```

Web-only worktrees can all use the same running backend on port 28793. [`web/README.md`](../web/README.md) covers how builds are embedded.

## Run the app

The Flutter app is in `flutter/` and asks for the server's address on first launch.

```sh
just app setup          # fetch dependencies and generate the GraphQL types
just app run            # the Linux desktop, or `just app run <device>`
just app run-emulator   # an Android emulator, with the video output it needs
```

From an Android emulator, the server on your machine is at `10.0.2.2:28793`. "Test devices" in [`flutter/AGENTS.md`](../flutter/AGENTS.md) covers emulators.

## Run the TV app

The TV app is in [`sveltetv/`](../sveltetv/README.md) and runs in a browser while you work on it. Arrow keys, Enter and Backspace stand in for the remote.

```sh
just tv setup
just tv dev          # http://localhost:5174, pointed at http://127.0.0.1:28793
```

[`PACKAGING.md`](PACKAGING.md#tv-app) covers sideloading on Android TV and LG webOS.

## Install plugins

Metadata, login, scrobbling and embeddings are WASM plugins. Build one and hot-reload it into the running server:

```sh
just plugin build tmdb   # by plugin id or crate name
just plugin dev tmdb     # symlinks into $XDG_CONFIG_HOME/noflex/plugins/
```

A plugin that needs an API key reads it from `$XDG_CONFIG_HOME/noflex/secrets/<plugin-id>.toml`; TMDb and TheTVDB ship with shared keys. [`PLUGINS.md`](PLUGINS.md) covers writing one.

## Check your work

```sh
just check fast <name>    # type-check one crate
just check crate <name>   # format, lint and test one crate
just check all            # every backend and client gate
just check nix            # nix flake check, as CI runs it
```

The GraphQL schema is code-first. After changing it, the drift test in `noflex-graphql` fails until you regenerate the SDL snapshot the clients validate against. Commit the snapshot with the change:

```sh
just server snapshot
```
