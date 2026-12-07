# NoFlex for Svelte TV

This port shares the SolidTV app's Android host and artwork. The Android TV and
LG webOS previews use `dev.noflex.tv.svelte` so they can install alongside
`dev.noflex.tv`, with their own sessions and device settings.

From the NoFlex worktree, enter the default Nix shell and install the locked
dependencies, including the pinned [Svelte TV v0.1.0 release](https://github.com/GodTamIt/svelte-tv/releases/tag/v0.1.0):

```sh
nix develop
just svelte-tv setup
just svelte-tv check
just svelte-tv dev http://127.0.0.1:28793
```

For a browser development build, run `(cd sveltetv && npm run build)` from the
NoFlex worktree. It uses the same TV scene with keyboard and mouse input and the
HTML video adapter instead of Media3.

All builds use Houdini-generated operations and the same
GraphQL schema as the web app. The TV uses the Houdini runtime directly so each
viewer gets a separate cache without requiring SvelteKit.

## Android TV preview

With a TV connected in `adb devices`:

```sh
just svelte-tv package
just svelte-tv install -s YOUR_TV_SERIAL
adb -s YOUR_TV_SERIAL shell am start -n dev.noflex.tv.svelte/dev.noflex.tv.MainActivity
```

The debug-signed APK is `dist/tv/noflex-tv-svelte-android.apk`. If you use a demo
server on your workstation, give the TV the workstation's LAN address and start
the demo with a matching `--bind` and `--advertise`; the TV cannot reach your
workstation's loopback address.

## LG webOS preview

Run `just svelte-tv build webos` to stage the classic bundle, app manifest and
LG icons in `sveltetv/dist/webos/`. To package and optionally sideload it, enable
[Developer Mode](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app)
on the TV and register it as a device in the webOS CLI:

```sh
just svelte-tv package webos
(cd sveltetv && npx ares-install --device YOUR_TV ../dist/tv/dev.noflex.tv.svelte_0.0.1_all.ipk)
```

The preview appears as **NoFlex (Svelte)**. `just svelte-tv install` remains
Android-only. On webOS the packaged app runs from `file://` with a `null` origin.
Leave the server's `cross_origin` setting enabled (the default), and create the
first account in a browser before connecting the TV: the server won't answer
cross-origin requests until that account exists.

Compatibility on physical LG TVs is unknown. `just tv package webos` still
builds SolidTV, and release jobs are unchanged.
