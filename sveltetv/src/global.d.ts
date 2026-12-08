// SPDX-License-Identifier: AGPL-3.0-only

/// <reference types="vite/client" />
/// <reference types="svelte-tv-native/vector-assets" />

declare const __DEV__: boolean;
declare const __TARGET__: "browser" | "android" | "webos" | "tizen";

interface Window {
  tizen?: import("$lib/tizen.js").Tizen;
}
