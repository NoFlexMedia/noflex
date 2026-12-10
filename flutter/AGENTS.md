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
└── utils/            # format, tracks, images, stills, categories, merge
packages/noflex_video_ios/  # iOS's video output, replacing media_kit_libs_ios_video
shaders/                    # fragment shaders, listed under flutter: shaders: in pubspec.yaml
tool/make_decoder_probes.sh # regenerates assets/decoder-probes/
```

- [`lib/features/player/AGENTS.md`](lib/features/player/AGENTS.md): player, mini player, decoders, streams, quality, PiP.
- [`packages/noflex_video_ios/AGENTS.md`](packages/noflex_video_ios/AGENTS.md): iOS's picture, PiP and background playback.
- [`lib/features/auth/AGENTS.md`](lib/features/auth/AGENTS.md): signing in, profiles, PINs, deleting an account.
- [`lib/features/downloads/AGENTS.md`](lib/features/downloads/AGENTS.md): transfers, accounts, offline copies, iOS background rules.
- [`lib/features/cast/AGENTS.md`](lib/features/cast/AGENTS.md): Google Cast sender.
- [`lib/features/connect/AGENTS.md`](lib/features/connect/AGENTS.md): NoFlex Connect, steering other devices and receiving music.
- [`lib/features/admin/AGENTS.md`](lib/features/admin/AGENTS.md): Administration.
- [`lib/features/setup/AGENTS.md`](lib/features/setup/AGENTS.md): the setup guide, first run included.
- [`lib/features/photos/AGENTS.md`](lib/features/photos/AGENTS.md): the viewer's Photos library, its timeline and viewer, uploads and camera-roll backup.
- [`lib/features/books/AGENTS.md`](lib/features/books/AGENTS.md): book and audiobook pages, the reader, the audiobook player and the shelf.
- [`lib/features/music/AGENTS.md`](lib/features/music/AGENTS.md): play queues, the music engine (gapless, sweet fades, leveling, equalizer, bit-perfect), the Music pages, Now playing and Android Auto.

## Reactivity: signals only

`test/conventions_test.dart` fails on any other reactivity: no `setState`, `ChangeNotifier`, `ValueNotifier`, `StreamBuilder`, `FutureBuilder`, Provider, Riverpod or bloc.

- `signal()` holds state, `computed()` derives it, `batch()` groups writes, `effect()` reacts outside the tree.
- `SignalBuilder` is the rebuild boundary, `SignalWidget` for a whole small widget; keep them tight. Not `Watch`, `SignalsMixin` or `.watch(context)`, which signals 7 deprecated.
- **Bridge external state once, at the seam**: media_kit in `PlayerController`, Ferry in `graphql/query.dart`, background_downloader in `DownloadsService`, connectivity in `NetworkService`. Nothing downstream listens to a stream.
- `StatefulWidget` is for lifecycle and imperative objects only (`TextEditingController`, `FocusNode`, creating and disposing a controller).

## Dependency injection

Read services with `getIt<T>()` from `di.dart`, never Provider or `InheritedWidget`. Headless Photos backup runs in its own isolate, with no `getIt`.

## Navigation

No router, no named routes.

- `_AppFrame` (`app.dart`) switches on `SessionService.phase`; signing in, signing out and switching profile only flip the phase.
- `AppShell` keeps tab roots alive in an `IndexedStack`. Pages go on the content navigator with `NavService.push`, beside the navigation.
- The full player (`FullWindowRoute`, pushed by `PlaybackService`), sheets and dialogs (`openSheet`) go on the root navigator.
- Destinations beyond the tabs are places (`NavPlace`): `NavService.open` replaces the current one, `push(page, place:)` pushes one. Everything opened from a place stays in it.
- **What the sidebar, rail, phone bar and Browse list is `features/shell/navigation.dart`**, a port of the web's `$lib/navigation.svelte.ts`: each viewer's order and hidden set from `navigationPreferences`. Keep its ids, default order and how a saved order is filled in the same as the web's; never list destinations in a widget of their own.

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
- Never `run` a request equal to one a `Query` on screen holds (same operation, variables and fetch policy): Ferry takes them as one, and the `run` fails as unreachable. Give it another fetch policy.
- Linked servers: pass `server:` to `GraphqlService.run` or `clientFor`. Response paths are relative to the server that sent them (`TokenStore.absolute`, `WorkSummary.fromCard(server:)`).

## Discovery and requests

- **`features/discover/requests.dart` is the one home for titles outside the library**, as `$lib/requests.svelte.ts` is the web's: whether Discover shows (`RequestsService.status`), what a status reads as (`statusLabel`), the request sheet (`openRequest`), the watchlist and the unread count. Cards, pages and menus call these; never a sheet, status map or watchlist of their own.
- A discovered title (`Discovered`) has no id, so the cache never updates its `request`: draw `requestFor(item)`, which prefers what `mediaRequestUpdates` pushed. Lists of requests read themselves again whenever `RequestsService.pushed` changes.
- Discovery artwork is `/discover/images/…`, signed per image, so it loads without the session's token; `Discovered.art` asks for a backdrop's full size.
- **A Discover filter is a `DiscoverFilter` in a signal** the grid and the sheet share (`discover_filter.dart`, `filter_sheet.dart`); the provider's ids are named through `DiscoverChoices.of`. A `DiscoverChoice` is keyed by `value`, not `id`, so Ferry never merges a genre and a service that share a number.

## NoFlex Connect

`features/connect/` steers the viewer's other devices, and lets music be sent here; see [`lib/features/connect/AGENTS.md`](lib/features/connect/AGENTS.md).

- `ConnectService` holds where Play goes; `PlaybackService.playWork` hands the title to `ConnectService.cast` while a device is chosen, and music hands over its whole queue (`castQueue`). A watch room's title still plays here.
- A command names the title or the queue, not a file: the device picks its own version.

## Motion and loading

The design is in [`DESIGN.md`](../DESIGN.md); the app's pieces are named there.

- Timing comes from `NfMotion`. Check `MediaQuery.disableAnimationsOf` wherever you start motion yourself.
- `AmbientGlow` goes inside a page, behind its content: routes are opaque, so a tint under the shell never shows.

## Still images

**A picture that may not be JPEG, PNG, GIF, WebP or BMP goes through `utils/stills/`.** `StillImage` hands Flutter what it reads and decodes the rest (HEIF, AVIF, JPEG XL, TIFF) with the app's own libmpv: one headless mpv per image through its public software render API, in worker isolates, at the size it's drawn, turned as the file says. The app ships no other image decoder.

- Photos builds on it: `photoStill` for a photo's own files from the server, `devicePicture` for the device's.
- JPEG XL needs libjxl in [ffmpeg-builds](../packaging/libmpv/AGENTS.md)' SDK, which a release requires; nixpkgs' libmpv in the Nix shells has none, so `test/stills_test.dart` covers HEIF, AVIF and TIFF.
- mpv keeps no alpha from an AVIF or HEIF (FFmpeg demuxes it as a stream of its own) and no flip, only rotation.

## Licenses

You → About lists every license in the build: Flutter's registry plus `assets/licenses/manifest.json` (`services/licenses.dart`).

- **`assets/licenses/` is generated** by `cargo xtask third-party sync` from `packaging/third-party/apps.toml`. Change the record, never the assets ([`packaging/AGENTS.md`](../packaging/AGENTS.md)).
- The record covers what Flutter can't see: each platform's libmpv and what it links, Windows' ANGLE, PDFium (pdfrx downloads it as the app builds), CwlCatchException (Swift Package Manager fetches it for speech_to_text on iOS and macOS) and Inter. A new Dart package needs nothing, unless it fetches native code of its own.

## Test devices

`nix develop` provides the emulator. AVDs live in `.cache/android/avd`, per checkout.

```bash
avdmanager create avd -n noflex_fold -k "system-images;android-36;google_apis_playstore;x86_64" --device pixel_fold
emulator -avd noflex_fold -no-window -gpu host -no-boot-anim   # drop -no-window to watch it
adb exec-out screencap -d <display id> -p > shot.png           # foldables have two displays; ids from `adb shell dumpsys SurfaceFlinger --display-id`
```

- **Build for the emulator with `--dart-define=NOFLEX_ANDROID_VO=mediacodec_embed`**, or nothing displays: libmpv's `gpu` output can't get an EGL context there. It shows only hardware-decoded H.264, HEVC and VP9, without subtitles; AV1 and subtitles need a real device or Linux.
- On the emulator a ready version started from the top jumps about 10 s in. It is fine on Linux.
- The server is at `10.0.2.2` from inside the emulator.
- A debug-only `FormatException` from `NativeReferenceHolder` after killing the emulator mid-write goes away with `adb shell pm clear dev.noflex.app`.

## Conventions

- Build UI from `widgets/` and the tokens in `theme.dart`; never hard-code colors or radii.
- **Draw chips and counts only with `NfChip`, `NfStatusChip` and `NfBadge`** (`widgets/nf_chip.dart`, DESIGN.md's Chips and badges), never a capsule of your own. `test/chips_test.dart` holds their geometry and fails on a chip, badge or capsule built anywhere else; a capsule that isn't a chip (a button, a bubble, a meter) goes in its `pillsAllowed` with why.
- Request and report statuses read through `utils/status_chip.dart`, a port of `lib/ts/status.ts` held to `lib/status-cases.json`: change both together, and never word or colour a status at its call site.
- Icons are Phosphor (`package:phosphor_icons`), never Material `Icons.*`. Brand marks come from `package:simple_icons` only through `utils/device_icon.dart`, a port of `lib/ts/device.ts`.
- Draw SVGs with `jovial_svg`, not `flutter_svg`.
- Fonts are bundled. Set Inter's weight through `nfText`, as `fontWeight` alone doesn't move a variable font.
- Only provider credits (`features/detail/attributions.dart`) and quoted text's credit (`widgets/source_credit.dart`, whose license asks for the links) open a browser, as TheTVDB's terms ask; other links are shown to copy. Credit quoted text only with `SourceCredit`; `test/source_credit_test.dart` holds that.
- Wrap user-triggered mutations in `ToastService.attempt`.
- A title's actions live in `features/detail/work_actions.dart`, shared by its page and its cards' menu (`openWorkMenu`). Add an action there.
- **A search or free-text field takes `NfField(voice: true)`** (DESIGN.md's Voice input); only `widgets/voice_input.dart` reaches `speech_to_text`, and `test/voice_input_test.dart` fails on a Music or Search field without `voice:`.
- Every source file starts with an SPDX header, generated platform boilerplate included.
- Put Unicode (`’`, `·`, `–`) directly in strings.
