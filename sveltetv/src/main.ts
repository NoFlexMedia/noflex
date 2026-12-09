// SPDX-License-Identifier: AGPL-3.0-only

import { activeElement, Config, createRenderer, loadFonts, useFocusManager } from "svelte-tv-native";
import { PackagedWebPlatform } from "svelte-tv-native/packaged";
import { player } from "$lib/playback.svelte.js";
import { start } from "$lib/session.svelte.js";
import { registerShaders } from "$lib/shaders.js";
import { registerTizenKeys } from "$lib/tizen.js";
import { sceneSize } from "$lib/viewport.js";
import { color, ease, type } from "./theme.js";
import { fonts } from "./fonts.js";
import App from "./App.svelte";

const webos = __TARGET__ === "webos";
const tizen = __TARGET__ === "tizen";
const packaged = webos || tizen;
const keys = {
  Back: ["Back", "GoBack", "BrowserBack", "Backspace", "Escape", 8, 27, ...(webos ? [461] : tizen ? [10009] : [])],
  Enter: ["Enter", "Select", 13],
  Play: ["MediaPlay", "Play", 415],
  Pause: ["MediaPause", "Pause", 19],
  PlayPause: ["MediaPlayPause", "PlayPause", 179, ...(tizen ? [10252] : [])],
  Stop: ["MediaStop", "Stop", 413],
  FastForward: ["MediaFastForward", "FastForward", 417],
  Rewind: ["MediaRewind", "Rewind", 412],
  Next: ["MediaTrackNext", 176, ...(webos ? [425] : tizen ? [10233] : [])],
  Previous: ["MediaTrackPrevious", 177, ...(webos ? [424] : tizen ? [10232] : [])],
  Menu: ["ContextMenu", "Info", 93, 457],
};

async function mount() {
  const target = document.getElementById("app");
  if (!target) throw new Error("Missing TV scene container");
  // Opening from standby can load the WebView before it has a viewport.
  do {
    await new Promise(requestAnimationFrame);
  } while (document.hidden || !target.clientWidth || !target.clientHeight);
  const { appWidth, appHeight, physicalRatio, scale, originX, originY } =
    sceneSize(target.clientWidth, target.clientHeight, devicePixelRatio);

  Config.animationsEnabled = !matchMedia("(prefers-reduced-motion: reduce)").matches;
  Config.animationSettings = { duration: 240, easing: ease.out };
  Config.fontSettings = { fontFamily: "Inter", fontSize: type.body, color: color.text };
  Config.fontWeightAlias = { 400: "", regular: "", semibold: 600, bold: 700 };
  Config.preventDefaultOnHandledKeys = true;
  // Some Android WebViews omit repeat on key-downs but still send key-up.
  if (__TARGET__ === "android") Config.inferKeyRepeat = 2000;

  const scene = createRenderer({
    appWidth,
    appHeight,
    deviceLogicalPixelRatio: scale,
    devicePhysicalPixelRatio: physicalRatio,
    clearColor: 0,
    textureMemory: { criticalThreshold: 200e6, targetThresholdLevel: 0.8 },
    platform: packaged ? PackagedWebPlatform : undefined,
    // Image workers use XHR directly, bypassing the packaged platform.
    numImageWorkers: !packaged && typeof createImageBitmap === "function" ? 1 : 0,
    imageDecodeConcurrency: typeof createImageBitmap === "function" ? 4 : 2,
    boundsMargin: 400,
    defaultShaders: false,
  }, target);
  registerShaders(scene.renderer as Parameters<typeof registerShaders>[0]);
  const stopKeys = useFocusManager(keys);
  if (tizen) registerTizenKeys();
  try {
    await loadFonts(fonts);
    const afterSceneDraw = (show: () => void) => {
      const { renderer } = scene;
      if ("requestRender" in renderer && "on" in renderer && "off" in renderer) {
        const stop = () => renderer.off("frameTick", onTick);
        const onTick = () => {
          stop();
          // The tick precedes the draw; the microtask runs after it, before paint.
          void Promise.resolve().then(show);
        };
        renderer.on("frameTick", onTick);
        renderer.requestRender();
        return stop;
      }
      const frame = requestAnimationFrame(show);
      return () => cancelAnimationFrame(frame);
    };
    scene.render(App, { originX, originY, afterSceneDraw });
    // The focused node's path, for driving a dev build headlessly; builds leave it out.
    if (__DEV__) Object.assign(window, { __focus: () => { const path: string[] = []; for (let node = activeElement(); node; node = node.parent) path.push(node.id ?? node.constructor.name); return path.join(" < "); } });
    void start();
  } catch (error) {
    stopKeys();
    await scene.destroy();
    throw error;
  }
  if (__TARGET__ === "browser") {
    // The scene size is fixed once the canvas starts.
    let resizing: ReturnType<typeof setTimeout> | undefined;
    window.addEventListener("resize", () => {
      clearTimeout(resizing);
      resizing = setTimeout(() => { if (!player.current) location.reload(); }, 300);
    });
  }
}

void mount().catch((error: unknown) => {
  console.error("Could not start NoFlex TV", error);
  const target = document.getElementById("app");
  if (target) target.textContent = "NoFlex TV could not start. Close the app and try again.";
});
