# Shared Code

`lib/` holds source more than one client imports, split by language. Only `lib/ts/` exists: Rust shares through `backend/`'s workspace, and Flutter is a single project.

## `lib/ts/`

- Clients consume it as source through an alias in their bundler and tsconfig, with no package or build step: `$codecs` is `lib/ts/codecSupport.ts`, `$devices` is `lib/ts/device.ts`, `$quality` is `lib/ts/quality.ts`, and `$segments` is `lib/ts/segments.ts`.
- **Files here import nothing from a client**, and nothing that needs an install: `lib/ts/` has no `node_modules`, and each client must build it without the other's.
- It keeps its own `tsconfig.json` because bundlers pick a file's tsconfig by walking up from it. Each client type-checks what it imports under its own settings.
- `device.ts` says what a device is and leaves its icon to each client: `web/`'s `DeviceIcon`, `solidtv/`'s `BRAND_ICONS`. `flutter/lib/utils/device_icon.dart` ports its table, so a new brand goes in all three, and in the tests they each hold of that table.
- `flake.nix`'s `web` fileset takes all of `lib/ts/`, but `site`'s takes only `codecSupport.ts`: a new file the receiver bundle imports must be added there, or the Nix build can't see it.
- `quality.ts` is the quality menu's choice and Auto's policy (`AutoQuality`): when to leave the original for the server's ladder and when to go back, the one move no player's own ABR makes. `flutter/lib/features/player/quality.dart` ports it, so a threshold changes in both.
- `segments.ts` is what a player offers during a recap, intro, credits or preview: to skip it, or Up Next when the credits run to the end. Credits a scene follows skip to the scene. `flutter/lib/features/player/segments.dart` ports it.
- `codecSupport.ts` probes through a `ProbeEnv`: this browser's media stack, or `probeElsewhere`, a device answering `MediaQuestion`s: the Cast receiver runs it on itself, bundled by `site/scripts/cast-receiver.js`.
- **HDR ranges are reported only where they come out right** (`ProbeEnv.presentsHdr`): on an HDR display, or in desktop Chromium on an SDR one (`mapsHdrToSdr`), whose GPU compositor tone-maps PQ correctly. Everywhere else the server tone-maps: Firefox and software-rendered Chromium (SwiftShader) draw PQ as SDR, washed out. Only Linux Chromium with PQ has been checked; HLG and Windows or macOS Chromium take the same path untested.
- `decodingInfo` can't tell whether HDR looks right: Firefox answers yes to every HDR configuration, HDR10+ included, and Chrome answers for the decoder, not the display.
