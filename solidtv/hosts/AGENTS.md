# Hosts

`hosts/` holds the shell for each device family. Android and Apple have their own [`android/AGENTS.md`](android/AGENTS.md) and [`nativescript/AGENTS.md`](nativescript/AGENTS.md); Tizen and webOS, packaged web apps with no native code, are below.

- **Packaged apps load from `file://`**, where Chromium refuses module scripts for want of a MIME type, so `tizen` and `webos` build one classic bundle (`renderModernChunks: false`).
- **Their origin is `null`.** The server's CORS layer answers it except before the first account exists, so setup happens in a browser, and the app says so.
- **Tizen:** `tvinputdevice.registerKeyBatch` (`lib/host.ts`) is what makes media keys reach the page. Signing needs Samsung's `tizen` CLI and a certificate profile (`TIZEN_PROFILE`), in neither nixpkgs nor npm, so `just tv package tizen` stops at the ready folder without them. The `tizen:application` id in `tizen/config.xml` is a placeholder.
- **webOS:** `disableBackHistoryAPI` in `webos/appinfo.json` hands the app Back, and `window.close()` leaves. The Magic Remote points, so `useMouse` is on here and in `browser`.
