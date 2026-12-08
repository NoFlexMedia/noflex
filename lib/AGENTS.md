# Shared Code

`lib/` holds source more than one client imports, split by language. Only `lib/ts/` exists: Rust shares through `backend/`'s workspace, and Flutter is a single project.

## `lib/ts/`

- **Code shared here isn't copied into a client.** A helper both `web/` and `sveltetv/` need moves here. Clients import it as source through an alias in their bundler and tsconfig (`$codecs`, `$devices`, `$quality`, `$segments`, `$format`, `$tracks`, `$player`, `$refresh`, `$status`), with no package or build step.
- **Files here import nothing from a client**, and nothing that needs an install: `lib/ts/` has no `node_modules`. They import each other by relative path without an extension (`./quality`), since each client resolves them under its own settings.
- It keeps its own `tsconfig.json` because bundlers pick a file's tsconfig by walking up from it. Each client type-checks what it imports under its own settings.
- **Flutter ports some of it**, so a change lands in both: `quality.ts` (`flutter/lib/features/player/quality.dart`), `segments.ts` (`segments.dart` beside it), `player.ts`'s seek-bubble run (`seek_run.dart`, and a copy in `cast/receiver/v1/receiver.js`), `device.ts`'s table (`flutter/lib/utils/device_icon.dart`, with each client's tests of it), and `status.ts`, how a request's or report's status reads as a chip (`flutter/lib/utils/status_chip.dart`).
- **`lib/status-cases.json` is the contract for `status.ts`**: `sveltetv/src/lib/status.test.ts` and `flutter/test/status_chip_test.dart` both check their table against it, so a label, tone or icon changes in the fixture and both ports together. The TV draws icons from a sprite sheet: an icon new to the table goes into `sveltetv/scripts/build-icons.mjs` too.
- **`listening.ts` (`$listening`) holds the speed and sleep-timer rules**: ranges, presets, labels, and how a remote's held key steps (`nudge`). The app ports it (`flutter/lib/features/books/listening.dart`), and `lib/listening-cases.json` is the contract both are tested against (`sveltetv/src/lib/listening.test.ts`, `flutter/test/listening_test.dart`): change a rule there and in both ports.
- `flake.nix`'s `site` fileset takes only `codecSupport.ts`, for the Cast receiver's bundle: a file that bundle imports must be added there, or the Nix build can't see it.
- **HDR ranges are reported only where they come out right** (`ProbeEnv.presentsHdr`): on an HDR display, or in desktop Chromium on an SDR one (`mapsHdrToSdr`), whose GPU compositor tone-maps PQ correctly. Elsewhere the server tone-maps: Firefox and software-rendered Chromium draw PQ washed out, and `decodingInfo` can't tell (Firefox says yes to every HDR configuration; Chrome answers for the decoder, not the display). Only Linux Chromium with PQ has been checked.
