# Flutter Client

`flutter/` is the NoFlex app for Android, iOS, macOS, Windows and Linux: one codebase for phones, tablets, foldables and desktop windows.

## Commands

Run inside `nix develop` (or `nix develop .#flutter-only`) from `flutter/`:

```bash
flutter pub get
dart run build_runner build        # regenerate GraphQL types after any *.graphql or schema change
flutter run -d linux               # or an Android device; see "Test devices"
flutter analyze --no-pub           # must be clean before committing; infos count
flutter test                       # needs generated types
dart format .                      # 2-space, unlike the rest of the repo
```

- `__generated__/` is gitignored: a fresh checkout runs `build_runner` before anything resolves.
- An iOS build needs this tree's libmpv first: `just app libmpv-ios` (see [`packaging/libmpv/AGENTS.md`](../packaging/libmpv/AGENTS.md)).

## Layout

```
lib/
├── main.dart, app.dart, di.dart
├── theme.dart        # tokens ported from web/src/app.css, motion in NfMotion
├── layout/window.dart # size classes, folds, AdaptivePanes
├── graphql/          # schema.graphql, scalars.dart, query.dart (the Ferry-to-signals seam)
│   └── queries/      # one operation per file, one fragment per file
├── models/           # WorkSummary and MediaProbe: what the UI draws, mapped at the seam
├── services/         # singletons: tokens, graphql, session, nav, toast, network, watch state, PiP
├── features/<area>/  # screens, their controllers and services
├── widgets/          # nf_* kit, Artwork, WorkCard, Rail. Build UI from these
└── utils/            # format, tracks, images, categories, merge
packages/noflex_video_ios/  # iOS's video output, replacing media_kit_libs_ios_video
shaders/                    # fragment shaders, listed under flutter: shaders: in pubspec.yaml
tool/make_decoder_probes.sh # regenerates assets/decoder-probes/
```

- [`lib/features/player/AGENTS.md`](lib/features/player/AGENTS.md): player, mini player, decoders, streams, quality, PiP.
- [`packages/noflex_video_ios/AGENTS.md`](packages/noflex_video_ios/AGENTS.md): iOS's picture, PiP and background playback.
- [`lib/features/auth/AGENTS.md`](lib/features/auth/AGENTS.md): signing in, profiles, PINs, deleting an account.
- [`lib/features/downloads/AGENTS.md`](lib/features/downloads/AGENTS.md): transfers, accounts, offline copies, iOS background rules.
- [`lib/features/cast/AGENTS.md`](lib/features/cast/AGENTS.md): Google Cast sender.
- [`lib/features/admin/AGENTS.md`](lib/features/admin/AGENTS.md): Administration.
- [`lib/features/photos/AGENTS.md`](lib/features/photos/AGENTS.md): the viewer's Photos library, its timeline and viewer, uploads and camera-roll backup.

## Reactivity: signals only

`test/conventions_test.dart` fails on any other reactivity: no `setState`, `ChangeNotifier`, `ValueNotifier`, `StreamBuilder`, `FutureBuilder`, Provider, Riverpod or bloc.

- `signal()` holds state, `computed()` derives it, `batch()` groups writes, `effect()` reacts outside the tree.
- `SignalBuilder` is the rebuild boundary, `SignalWidget` for a whole small widget; keep them tight. Not `Watch`, `SignalsMixin` or `.watch(context)`, which signals 7 deprecated.
- **Bridge external state once, at the seam**: media_kit in `PlayerController`, Ferry in `graphql/query.dart`, background_downloader in `DownloadsService`, connectivity in `NetworkService`. Nothing downstream listens to a stream.
- `StatefulWidget` is for lifecycle and imperative objects only (`TextEditingController`, `FocusNode`, creating and disposing a controller).

## Dependency injection

Read services with `getIt<T>()` from `di.dart`, never Provider or `InheritedWidget`. `features/downloads/background_sync.dart` is the exception: it runs in its own isolate, with no `getIt`.

## Navigation

No router, no named routes.

- `_AppFrame` (`app.dart`) switches on `SessionService.phase`; signing in, signing out and switching profile only flip the phase.
- `AppShell` keeps tab roots alive in an `IndexedStack`. Pages go on the content navigator with `NavService.push`, beside the navigation.
- The full player (`FullWindowRoute`, pushed by `PlaybackService`), sheets and dialogs (`openSheet`) go on the root navigator.
- Destinations beyond the tabs are places (`NavPlace`): `NavService.open` replaces the current one, `push(page, place:)` pushes one. Everything opened from a place stays in it.

## Adaptive layout

Decide from available width through `layout/window.dart`, never from device checks.

- Navigation goes bottom bar, then rail (`>= 600`), then sidebar (`>= 1100`).
- Two-pane content uses `AdaptivePanes`, which splits on a vertical fold so neither pane straddles the hinge.

## GraphQL

Ferry, against `lib/graphql/schema.graphql`, a symlink to `backend/crates/noflex-graphql/tests/snapshots/schema.graphql`.

- **One operation per file, one fragment per file.** Ferry sends the whole generated document, so several operations are refused as too complex, and unused imported fragments fail validation. Import with `#import 'fragments/work_card.graphql'`.
- Screens read through `Query` (signals, cache then network); one-shot reads and mutations through `GraphqlService.run`, which throws `ApiError`, `ServerUnreachable` or `SessionExpired`.
- Ferry calls a response with only GraphQL errors "loading". `run` and `Query` handle it; code reading a response directly must too.
- Ferry has no `@Type_delete`: a removal ends in `Query.refetch`, and a sheet draws from the `Query`, not a copy of its rows.
- Map generated types to `WorkSummary` where they arrive; generated classes differ per operation and can't carry a linked server or sit in the offline manifest.
- Read play state through `WatchStateService`, inside a reactive scope, not from a card's fetched data.
- **Follow pushed status with `LiveQuery`, appended lists (logs) with `Tail`** (`graphql/query.dart`). Both poll while the socket is down.
- Linked servers: pass `server:` to `GraphqlService.run` or `clientFor`. Response paths are relative to the server that sent them (`TokenStore.absolute`, `WorkSummary.fromCard(server:)`).

## NoFlex Connect

`features/connect/` makes this app a remote for the viewer's other devices, not a receiver.

- `ConnectService` holds where Play goes; `PlaybackService.playWork` hands the title to `ConnectService.cast` while a device is chosen. A watch room's title still plays here.
- A command names the title, not a file: the device picks its own version.

## Motion and loading

The design is in [`DESIGN.md`](../DESIGN.md); the app's pieces are named there.

- Timing comes from `NfMotion`. Check `MediaQuery.disableAnimationsOf` wherever you start motion yourself.
- `AmbientGlow` goes inside a page, behind its content: routes are opaque, so a tint under the shell never shows.

## Licenses

You → About lists every license in the build: Flutter's registry plus `assets/licenses/manifest.json` (`services/licenses.dart`).

- **`assets/licenses/` is generated** by `cargo xtask third-party sync` from `packaging/third-party/apps.toml`. Change the record, never the assets ([`packaging/AGENTS.md`](../packaging/AGENTS.md)).
- The record covers what Flutter can't see: each platform's libmpv and what it links, Windows' ANGLE, and Inter. A new Dart package needs nothing.

## Test devices

`nix develop` provides the emulator. AVDs live in `.cache/android/avd`, per checkout.

```bash
avdmanager create avd -n noflex_fold -k "system-images;android-36;google_apis_playstore;x86_64" --device pixel_fold
emulator -avd noflex_fold -no-window -gpu host -no-boot-anim   # drop -no-window to watch it
adb exec-out screencap -d <display id> -p > shot.png           # foldables have two displays; ids from `adb shell dumpsys SurfaceFlinger --display-id`
```

- **Build for the emulator with `--dart-define=NOFLEX_ANDROID_VO=mediacodec_embed`**, or nothing displays: libmpv's `gpu` output can't get an EGL context there. It shows only hardware-decoded H.264, HEVC and VP9, without subtitles; AV1 and subtitles need a real device or Linux.
- On the emulator live channels show no picture, and a ready version started from the top jumps about 10 s in. Both are fine on Linux.
- The server is at `10.0.2.2` from inside the emulator.
- A debug-only `FormatException` from `NativeReferenceHolder` after killing the emulator mid-write goes away with `adb shell pm clear dev.noflex.app`.

## Conventions

- Build UI from `widgets/` and the tokens in `theme.dart`; never hard-code colors or radii.
- Icons are Phosphor (`package:phosphor_icons`), never Material `Icons.*`. Brand marks come from `package:simple_icons` only through `utils/device_icon.dart`, a port of `lib/ts/device.ts`.
- Draw SVGs with `jovial_svg`, not `flutter_svg`.
- Fonts are bundled. Set Inter's weight through `nfText`, as `fontWeight` alone doesn't move a variable font.
- Only provider credits (`features/detail/attributions.dart`) open a browser, as TheTVDB's terms ask; other links are shown to copy.
- Wrap user-triggered mutations in `ToastService.attempt`.
- A title's actions live in `features/detail/work_actions.dart`, shared by its page and its cards' menu (`openWorkMenu`). Add an action there.
- Every source file starts with an SPDX header, generated platform boilerplate included.
- Put Unicode (`’`, `·`, `–`) directly in strings.
