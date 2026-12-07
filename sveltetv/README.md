# NoFlex for Svelte TV

NoFlex's TV app uses Svelte TV for the scene and has sideloadable packages for
Android TV and LG webOS. Both packages use `dev.noflex.tv.svelte`. The hosts
are in `hosts/` and the bundled artwork and fonts are in `public/`.

From the NoFlex worktree, enter the default Nix shell and install the locked
dependencies, including the pinned [Svelte TV v0.1.0 release](https://github.com/GodTamIt/svelte-tv/releases/tag/v0.1.0):

```sh
nix develop
just tv setup
just tv check
just tv dev http://127.0.0.1:28793
```

`just svelte-tv` is an alias for `just tv`. `just tv build <target>` writes to
`sveltetv/dist/<target>/` for `browser`, `android` (the default) or `webos`.
The browser build is for development: it uses the same TV scene with keyboard
and mouse input and the HTML video adapter instead of Media3. It hasn't been
verified on Tizen, RDK or Apple TV.

All builds use Houdini-generated operations and the same
GraphQL schema as the web app. The TV uses the Houdini runtime directly so each
viewer gets a separate cache without requiring SvelteKit.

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

## LG webOS preview

Run `just tv build webos` to stage the classic bundle, app manifest and
LG icons in `sveltetv/dist/webos/`. To package and optionally sideload it, enable
[Developer Mode](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app)
on the TV and register it as a device in the webOS CLI:

```sh
just tv package webos
(cd sveltetv && npx ares-install --device YOUR_TV ../dist/tv/dev.noflex.tv.svelte_0.0.1_all.ipk)
```

The preview appears as **NoFlex (Svelte)**. `just tv install` is
Android-only. On webOS the packaged app runs from `file://` with a `null` origin.
Leave the server's `cross_origin` setting enabled (the default), and create the
first account in a browser before connecting the TV: the server won't answer
cross-origin requests until that account exists.

Playback on physical LG TVs, including Dolby Vision, is unverified. The TV
packages are for sideloading, not store releases.
