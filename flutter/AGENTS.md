# Flutter Client

`flutter/` is the NoFlex app for Android, iOS, macOS, Windows and Linux: one codebase, adapting to phones, tablets, foldables and desktop windows. Like every client it talks to the server only through GraphQL.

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

- `__generated__/` is gitignored, so a fresh checkout must run `build_runner` before anything resolves.
- An iOS build also needs this tree's libmpv first: `just app libmpv-ios` (see [`packaging/libmpv/AGENTS.md`](../packaging/libmpv/AGENTS.md)).

## Layout

```
lib/
├── main.dart, app.dart, di.dart
├── theme.dart        # tokens ported from web/src/app.css; dark only, as on the web
├── layout/window.dart # size classes, folds, AdaptivePanes
├── graphql/          # schema.graphql, scalars.dart, query.dart (the Ferry-to-signals seam)
│   └── queries/      # one operation per file, one fragment per file
├── models/           # WorkSummary and MediaProbe: what the UI draws, mapped at the seam
├── services/         # singletons: tokens, graphql, session, nav, toast, network, watch state, PiP
├── features/<area>/  # screens, their controllers and services
├── widgets/          # nf_* kit, Artwork, WorkCard, Rail. Build UI from these
└── utils/            # format, tracks, images, categories, merge
packages/noflex_video_ios/  # iOS's video output, replacing media_kit_libs_ios_video
tool/make_decoder_probes.sh # regenerates assets/decoder-probes/
```

Topic guides live beside their code:

- [`lib/features/player/AGENTS.md`](lib/features/player/AGENTS.md): mini player, decoders, streams and seeking, quality, tracks and picture-in-picture.
- [`packages/noflex_video_ios/AGENTS.md`](packages/noflex_video_ios/AGENTS.md): iOS's picture, PiP and background playback.
- [`lib/features/auth/AGENTS.md`](lib/features/auth/AGENTS.md): signing in, profiles, PINs, deleting an account.
- [`lib/features/downloads/AGENTS.md`](lib/features/downloads/AGENTS.md): transfers, accounts, offline copies, iOS background rules.
- [`lib/features/cast/AGENTS.md`](lib/features/cast/AGENTS.md): Google Cast sender.
- [`lib/features/admin/AGENTS.md`](lib/features/admin/AGENTS.md): Administration.

## Reactivity: signals only

`test/conventions_test.dart` fails on any other reactivity: no `setState`, `ChangeNotifier`, `ValueNotifier`, `StreamBuilder`, `FutureBuilder`, Provider, Riverpod or bloc.

- `signal()` holds state, `computed()` derives it, `batch()` groups writes, `effect()` reacts outside the tree.
- `SignalBuilder(builder: (context) => ...)` is the rebuild boundary; `SignalWidget` makes a whole small widget one. Keep them tight. Don't use `Watch`, `SignalsMixin` or `.watch(context)`: signals 7 deprecated them.
- **Bridge external state once, at the seam.** media_kit's streams are mirrored in `PlayerController`, Ferry's in `graphql/query.dart`, background_downloader's in `DownloadsService`, connectivity in `NetworkService`. Nothing downstream listens to a stream.
- `StatefulWidget` is for lifecycle and imperative objects only: `TextEditingController`, `FocusNode`, `PageController`, and creating or disposing a controller. Screen state is signals, on a controller class or in the `State`.

## Dependency injection

Read services with `getIt<T>()` from `di.dart`; never Provider or `InheritedWidget`. `BuildContext` is for framework state (theme, `MediaQuery`). The exception is `features/downloads/background_sync.dart`, which runs in its own isolate and has no `getIt`.

## Navigation

No router, no named routes.

- `_AppFrame` in `app.dart` switches on `SessionService.phase`; flipping the phase is all signing in, signing out and switching profile do.
- `AppShell` keeps tab roots alive in an `IndexedStack`.
- Pages push onto the content navigator with `NavService.push`, beside the navigation rather than over it.
- The full player (`fullWindowRoute`, pushed by `PlaybackService`), sheets and dialogs (`openSheet`) go on the root navigator.
- Android's back gesture goes to whichever page transition claims it, and a shell page's only knows it's on top of the content navigator. `_ContentRoute` turns its gesture off while anything on the root navigator covers the shell, so a swipe closes the sheet or player rather than the page under it.
- Destinations beyond the tabs are places (`NavPlace`). The sidebar goes to one with `NavService.open`, which replaces the current place and fades; a Browse tile pushes one with `push(page, place:)`.
- An observer on the content navigator keeps `NavService.place` current through every way of leaving. Everything opened from a place stays in it, so Movies stays lit under a film.

## Adaptive layout

Decide from available width through `layout/window.dart`, never from device checks.

- Navigation goes bottom bar, then rail (`>= 600`), then sidebar (`>= 1100`).
- The sidebar is the web's: the same destinations and foot, collapsing to icons with its button or `[`, remembered per device.
- Use `AdaptivePanes` for two-pane content. It splits on a vertical fold through the middle, so neither pane straddles the hinge.
- A list beside what it opens passes `splitOnFlatFold: false`: half a screen for a few words cramps the content, and a flat fold is no obstacle. A bent fold still divides them.
- The shell moves display features into its content's coordinates (`FoldsFromContent`), because a pane has no position until after its first layout, and a route's transition moves it after that.
- In tabletop posture the player gives the picture the top half and the controls the bottom.
- Rails and grids size from width, so more room shows more cards rather than bigger ones.

## GraphQL

Ferry, against `lib/graphql/schema.graphql`, a symlink to `backend/crates/noflex-graphql/tests/snapshots/schema.graphql`.

- **One operation per file, one fragment per file.** Ferry sends the whole generated document with every request, so a file holding several operations is refused as too complex, and imported fragments the operation doesn't use fail validation. Import with `#import 'fragments/work_card.graphql'`.
- Reads that drive a screen use `Query` (signals, cache then network). One-shot reads and mutations use `GraphqlService.run`, which throws `ApiError`, `ServerUnreachable` or `SessionExpired`. Requests that must not answer from cache set `FetchPolicy.NetworkOnly`.
- Ferry has nothing like Houdini's `@Type_delete`, so a removal ends in `Query.refetch`. A sheet draws from the `Query` rather than a copy of its rows, so it follows along.
- Ferry calls a response carrying only GraphQL errors "loading". `run` and `Query` account for that; anything new reading a response directly must too.
- A server refusing a non-null field leaves it out of the data, which Ferry turns into a deserialization failure. `refusalOf`, in a link outside auth, raises the real error first, so "invalid username or password" doesn't read as an unreachable server.
- Map generated types to `WorkSummary` where they arrive. Generated classes differ per operation and can't hold a linked server or sit in the offline manifest.
- `WatchStateService` holds progress and favorites as they change here, so cards update without refetching or writing to the cache. Read play state through it inside a reactive scope.
- Subscriptions go over `/graphql/ws`, which refuses an upgrade that names no subprotocol. `gql_websocket_link` speaks the legacy `graphql-ws`, so `_Transport` asks for it.
- **Follow pushed status with `LiveQuery`** (`graphql/query.dart`), and appended lists such as logs with `Tail`. Both poll only while `GraphqlService.socketOpen` is false or the subscription failed, since a proxy without WebSocket upgrades, or a reconnect, delivers nothing. The shell's "Can’t reach the server" (`features/shell/server_activity.dart`) means that fallback failed too.
- Linked servers: pass `server:` to `GraphqlService.run` or `clientFor`. API responses use paths relative to the server that sent them; `TokenStore.absolute` resolves the home server's, `WorkSummary.fromCard(server:)` a linked one's.

## NoFlex Connect

`features/connect/` controls the viewer's other devices: this app is a remote, not a receiver.

- `ConnectService` follows `connectDevices` (signals, from the shell's session phase) and holds the choice of where Play goes. `PlaybackService.playWork` hands the title to `ConnectService.cast` while a device is chosen; a watch room's title still plays here.
- A command names the title, not a file: the device picks its own version. Resume comes from the viewer's place on the server unless `fromStart` or a position says otherwise.
- `RemoteBar` shows whichever device is playing, over the bottom bar on a phone and over the content beside the navigation on wider windows. Position advances between reports from `ConnectService.now`; controls update at once and the device's next report corrects them.
- `ConnectButton` is on a title's actions only while a device is listening, as a cast button is.

## Motion and loading

The root `AGENTS.md`'s design language, in this app's pieces.

- Timing comes from `NfMotion`, the web's easings and durations. Check `MediaQuery.disableAnimationsOf` wherever you start motion yourself.
- Controls sink under a press with `NfPressable`, fed by `InkWell.onHighlightChanged` so a scroll taking over the gesture lifts them. Use `Press` and `NfSink` when only part of a control sinks, as `WorkCard` does.
- Material's ripple (`InkSparkle`) stays alongside the sink, and is enough on its own for a plain `InkWell` row. Route transitions stay native (`pageTransitionsTheme`).
- A card's picture flies into the page it opens with `PosterHero`. Tags are per card, since a title can be in several rails on one page, and fly only when both ends draw the same shape.
- `AmbientGlow` goes inside a page, behind its content: routes are opaque, so a tint under the shell never shows. Home has none, as its hero covers the part of the screen the tint reaches.
- A title still indexing (`WorkSummary.indexing`) gets `IndexingOverlay` from `Artwork`. Cards read a title that may have moved on since its list was fetched through `IndexingService.latest`, and one `worksById` every 4 s covers everything on screen. It isn't persisted to the offline manifest or followed on a linked server.
- Lists roll out with `Rollout` and `RolloutItem` (`widgets/rollout.dart`), the web's `.stagger`. Put the `Rollout` around content as it replaces its skeleton, since its clock starts when it mounts: an item a lazy list builds later just appears. Key it to roll out again (a new season); a paged list passes `length`. A card calls `Rollout.settle` as it opens its page, so the poster flying back lands on an opaque card.
- Playback starting or ending in the full player dims the page like a theater's lights (`FullWindowRoute(theater:)`, `lightsUp`). Moving to and from the mini player keeps the quick fade the picture flies through, and the next episode plays on without one. The player holds its picture until it's dark and is torn down only once the page is back.
- Loads draw in the content's shape with `NfSkeleton` and `NfSkeletonRows`. `CircularProgressIndicator` is for something underway rather than arriving: a busy button, a channel starting, buffering, the next page of a list.

## Licenses

You → About shows the app's version, its source, and every license in the build: Flutter's registry for Dart packages and the engine, plus what `services/licenses.dart` adds from `assets/licenses/manifest.json`.

- **`assets/licenses/` is generated** by `cargo xtask third-party sync` from `packaging/third-party/apps.toml`. Change the record, never the assets; [`packaging/AGENTS.md`](../packaging/AGENTS.md) says how, including what to do when media_kit moves.
- The record covers what Flutter can't see: the native libraries media_kit downloads prebuilt for each platform, iOS's own libmpv, and Inter. A new Dart package needs nothing.
- Linux plays through the system's libmpv, which the app doesn't ship; only mimalloc is linked in.

## Test devices

`nix develop` provides the emulator. AVDs live in `.cache/android/avd`, per checkout.

```bash
avdmanager create avd -n noflex_fold -k "system-images;android-36;google_apis_playstore;x86_64" --device pixel_fold
emulator -avd noflex_fold -no-window -gpu host -no-boot-anim   # drop -no-window to watch it
adb exec-out screencap -d <display id> -p > shot.png           # foldables have two displays; ids from `adb shell dumpsys SurfaceFlinger --display-id`
```

- **Build for the emulator with `--dart-define=NOFLEX_ANDROID_VO=mediacodec_embed`.** libmpv's `gpu` video output can't create an EGL context under the emulator's GL translation (`EGL_BAD_ATTRIBUTE`, in every `-gpu` mode), so nothing displays otherwise.
- `mediacodec_embed` skips libmpv's GL but shows only hardware-decoded frames, with no libass overlay. H.264, HEVC and VP9 display on the emulator; AV1 and subtitles need a real device or the Linux desktop.
- Live channels play without a picture on the emulator; they show one on Linux.
- On the emulator, a ready version started from the top jumps about 10 s in, from an internal seek just after it starts.
- The server is at `10.0.2.2` from inside the emulator.
- A debug-only `FormatException` from `NativeReferenceHolder` after killing the emulator mid-write goes away with `adb shell pm clear dev.noflex.app`.

## Conventions

- Build UI from `widgets/` and the tokens in `theme.dart`; don't hard-code colors or radii.
- Icons are Phosphor (`package:phosphor_icons`, a maintained fork of `phosphor_flutter`, which doesn't compile on current Flutter), never Material `Icons.*`. `actionIconTheme` covers the back and close arrows the framework draws itself.
- Device brands Phosphor lacks come from `package:simple_icons`, only through `utils/device_icon.dart`, a port of `lib/ts/device.ts` (see the design language in the root `AGENTS.md`).
- Draw SVGs with `jovial_svg`, not `flutter_svg`: flutter_svg ignores `<style>`, which draws most exported logos solid black.
- Fonts are bundled, since a self-hosted app can't fetch them from a CDN.
- Inter is a variable font: set weight through `nfText`, since `fontWeight` alone leaves the glyphs at the file's default.
- Only provider credits (`features/detail/attributions.dart`) open a browser (`url_launcher`), as TheTVDB's terms ask for a direct link. Other links, such as a plugin's homepage, are shown to copy.
- Wrap user-triggered mutations in `ToastService.attempt`.
- A title's actions live in `features/detail/work_actions.dart`, shared by its page and its cards' menu (`openWorkMenu`: a long press, a right click, or the ⋮ a pointer reveals). Add an action there, not to one of them.
- Every source file starts with an SPDX header, generated platform boilerplate included.
- Put Unicode (`’`, `·`, `–`) directly in strings.
