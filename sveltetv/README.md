# NoFlex for Svelte TV

NoFlex shares one Svelte TV scene across devices. The hosts are in `hosts/`
and the bundled artwork and fonts are in `public/`. A preview package is for
sideloading, not a claim of device or store support.

| Priority | Platform | Host and status |
| --- | --- | --- |
| Primary | Android TV / Google TV | Sideload preview: Android WebView and native Media3. |
| Primary | LG webOS | Sideload preview: packaged web app and HTML video. |
| Primary | Samsung Tizen | Sideload preview: signed web widget and HTML video. Start device testing with Tizen 6.0 (2021 models). |
| Primary | Amazon Fire TV | Fire OS can reuse the Android APK, pending device testing. [Vega OS](https://developer.amazon.com/apps-and-games/vega) devices need a separate host. |
| Primary | Apple TV | Planned: [Svelte TV's native canvas host](https://github.com/GodTamIt/svelte-tv-native/blob/v0.1.0/hosts/README.md#tvos-and-ios) with AVPlayer. A web wrapper won't work on tvOS. |
| Primary | Xbox One / Series X\|S | Planned: packaged [WebView2 host](https://learn.microsoft.com/en-us/microsoft-edge/webview2/get-started/winui2); verify the renderer, controller input and playback in Xbox Dev Mode. |
| Secondary | VIZIO OS (SmartCast) | Candidate for the hosted web app, subject to [partner onboarding](https://developer.vizio.com/) and on-device testing. |
| Secondary | VIDAA | Candidate for the hosted web app, subject to [partner onboarding](https://vidaasupport.freshdesk.com/support/solutions/articles/80001216175-new-app-partner-onboarding) and on-device testing. |

From the NoFlex worktree, enter the default Nix shell and install the locked
dependencies, including [`svelte-tv-native` 0.1.0](https://www.npmjs.com/package/svelte-tv-native/v/0.1.0) from npm:

```sh
nix develop
just tv setup
just tv check
just tv dev http://127.0.0.1:28793
```

`just svelte-tv` is an alias for `just tv`. `just tv build <target>` writes to
`sveltetv/dist/<target>/` for `browser`, `android` (the default), `webos`, or
`tizen`. The browser build is for development. It uses the same TV scene
with keyboard and mouse input and the HTML video adapter instead of Media3;
it is not an installable console or TV package.

All builds use Houdini-generated operations and the same
GraphQL schema as the web app. The TV uses the Houdini runtime directly so each
viewer gets a separate cache without requiring SvelteKit.

### Search smoke check

With Discover enabled, type a query, or speak it on an Android host that supports
voice search. The TV should ask only the library until you press **Search outside
your library**. With library hits too, the results become two labelled rails,
**In your library** above **Not in your library**, both on screen: Down from the
actions reaches the library rail, and Down again the outside one. Repeat from a
query with no library hits, and change the query while Discover is still
loading: the old rail must not appear.

From the keyboard, move Up to **Filters** (through the microphone if present).
Choose a media type, visible library and exact year, then press Back to apply.
Focus returns to Filters even if nothing matches. Moving into the grid should
hide the keyboard and widen the grid; Left from its first column restores typing.
A focused card's title that doesn't fit scrolls after a moment.
Check that only meaning-only hits have the accent **Meaning match** line, a credit's
Search link still searches literally, and audiobooks are included but ebooks are not.

## Android TV preview

In the default Nix shell (`nix develop`), connect a TV that shows up in
`adb devices`:

```sh
just tv package android
just tv install -s YOUR_TV_SERIAL
adb -s YOUR_TV_SERIAL shell am start -n dev.noflex.tv.svelte/dev.noflex.tv.MainActivity
```

The debug-signed APK is `dist/tv/noflex-tv-svelte-android.apk`. If you use a demo
server on your workstation, give the TV the workstation's LAN address and start
the demo with a matching `--bind` and `--advertise`; the TV cannot reach your
workstation's loopback address.

Use the same APK on Fire OS-based Fire TV devices with ADB debugging on.
The APK needs Android API 23 or newer and a WebView that runs the TV scene.
[Fire OS 6](https://developer.amazon.com/docs/fire-tv/fire-os-overview) is the
first Fire OS version that meets the Android API requirement. The preview is
unverified on Fire TV and is not a Vega OS package or an Amazon Appstore release.

## LG webOS preview

Run `just tv build webos` to stage the classic bundle, app manifest and
LG icons in `sveltetv/dist/webos/`. To package and optionally sideload it, enable
[Developer Mode](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app)
on the TV and register it as a device in the webOS CLI:

```sh
just tv package webos
(cd sveltetv && npx ares-install --device YOUR_TV ../dist/tv/dev.noflex.tv.svelte_0.0.1_all.ipk)
```

The preview appears as **NoFlex**. `just tv install` is
Android-only. On webOS the packaged app runs from `file://` with a `null` origin.
Leave the server's `cross_origin` setting enabled (the default), and create the
first account in a browser before connecting the TV: the server won't answer
cross-origin requests until that account exists.

Playback on physical LG TVs, including Dolby Vision, is unverified.

## Samsung Tizen preview

Install [Tizen Studio with the TV and Samsung Certificate extensions](https://developer.samsung.com/smarttv/develop/getting-started/setting-up-sdk/installing-tv-sdk.html),
turn on Developer Mode on the TV, and create a Samsung signing profile for
that device. Put Tizen Studio's `tizen` CLI on `PATH` and check `tizen version`
in the packaging shell. The Linux SDK launcher expects `/bin/bash`, which a
stock NixOS setup lacks. If the CLI can't find the profile, point it at
Certificate Manager's file with
`tizen cli-config "default.profiles.path=/path/to/profiles.xml"`.

```sh
TIZEN_PROFILE=YOUR_PROFILE just tv package tizen
```

`just tv build tizen` stages the widget without signing. The packaging command
builds and signs it, then writes a `.wgt` to `dist/tv/`. Install the signed widget
with Tizen Studio or `tizen install`; `just tv install` is Android-only.
The widget loads a classic bundle from `file://`, as on webOS. Keep the
server's `cross_origin` setting enabled and set up its first account in a
browser. Playback and remote input on physical Samsung TVs are unverified.
The preview uses HTML video; validate server-transcoded HLS before deciding
whether it needs a [Samsung AVPlay adapter](https://developer.samsung.com/smarttv/develop/guides/multimedia/media-playback/using-avplay.html).

## Qualifying a new TV host

A package that builds is not yet a supported target. On the oldest device we
intend to support, verify startup, D-pad and Back, QR sign-in and session
restore, and both direct play and server-transcoded playback (seek, audio,
subtitles, resume and suspend). Advertise codec and HDR capabilities only
where they work on the device.

Keep the shared Svelte scene. Platform-specific storage, input, lifecycle,
networking and video belong in the host. For Xbox and the hosted apps, test
access to a LAN server from the app's actual origin: an HTTPS app may be
blocked from reaching a plain HTTP or private-network server. Do not disable
origin security or require a public server to work around it.
