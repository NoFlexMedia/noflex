// SPDX-License-Identifier: AGPL-3.0-only

import { useNavigate } from "@solidjs/router";
import { createEffect, createSignal, Match, onCleanup, onMount, Show, Switch, useContext, type ParentProps } from "solid-js";
import { useFocusManager, useMouse } from "@solidtv/solid/primitives";
import { clearKeepAliveRoute } from "@solidtv/solid/primitives/router";
import type { KeyMap } from "@solidtv/solid";
import { originX, originY } from "$lib/viewport.js";
import { SCREEN, theater } from "../theme.js";
import { host } from "$lib/host.js";
import { richMotion } from "$lib/motion.js";
import { closePlayer, player } from "$lib/playback.js";
import { startRemote } from "$lib/remote.js";
import { startSetUpReceiver } from "$lib/setUp.js";
import { app, changeServer, checkSetup, start } from "$lib/session.js";
import { listAccounts, serverOrigin } from "$lib/tokens.js";
import { poll, ui } from "$lib/ui.js";
import Backdrop from "$components/Backdrop.js";
import BrandMark from "$components/BrandMark.js";
import Button from "$components/Button.js";
import HandOff from "$components/HandOff.js";
import Player from "$components/player/Player.js";
import Sheet from "$components/Sheet.js";
import State, { ChangeServerContext } from "$components/State.js";
import Toaster from "$components/Toaster.js";
import Connect from "$pages/Connect.js";
import Login from "$pages/Login.js";
import Profiles from "$pages/Profiles.js";

const SETUP_POLL_MS = 5000;

/** A server nobody has set up: that happens in a browser, and this follows along. */
function Setup() {
  const requestChangeServer = useContext(ChangeServerContext);
  onMount(() => onCleanup(poll(() => void checkSetup(), SETUP_POLL_MS)));
  return (
    <HandOff
      autofocus
      eyebrow="FIRST RUN"
      title="Set up NoFlex from your phone or computer"
      message="This server has no accounts yet. Create the administrator there, then add your media. This screen moves on by itself."
      url={serverOrigin() ?? ""}
    >
      <Button size="lg" kind="primary" icon="arrow-clockwise" label="Check now" onEnter={() => { void checkSetup(); return true; }} />
      <Button size="lg" icon="globe" label="Change server" onEnter={requestChangeServer} />
    </HandOff>
  );
}

// The framework reads `event.key` before `event.keyCode`, so the names TVs report
// have to be listed, not just their codes. Back: Tizen 10009, webOS 461. Media keys
// are the same codes on both; the Siri Remote and WebView name them instead.
const KEYS: Partial<KeyMap> = {
  Back: ["Back", "GoBack", "Backspace", "BrowserBack", "Escape", 8, 27, 461, 10009],
  Left: ["ArrowLeft", "Left", 37],
  Right: ["ArrowRight", "Right", 39],
  Up: ["ArrowUp", "Up", 38],
  Down: ["ArrowDown", "Down", 40],
  Enter: ["Enter", "Select", 13],
  Play: ["MediaPlay", "Play", 415],
  Pause: ["MediaPause", "Pause", 19],
  PlayPause: ["MediaPlayPause", "PlayPause", 10252, 179],
  Stop: ["MediaStop", "Stop", 413],
  FastForward: ["MediaFastForward", "FastForward", 417],
  Rewind: ["MediaRewind", "Rewind", 412],
  // A card's menu: a keyboard's or Fire TV's menu key (the Android host names it), and Info
  // on Samsung's remotes (457, registered in `lib/host.ts`) and Android's.
  Menu: ["ContextMenu", "Info", 93, 457],
};

export default function App(props: ParentProps) {
  useFocusManager(KEYS);
  // A desktop mouse, and LG's Magic Remote, which points: hovering focuses, a click is Enter.
  if (__TARGET__ === "browser" || __TARGET__ === "webos") useMouse();
  // Whoever watches next starts at Home, and not with what kept-alive pages or the player held for the last viewer.
  const navigate = useNavigate();
  createEffect(() => {
    if (app.phase !== "auth" && app.phase !== "profiles") return;
    clearKeepAliveRoute();
    closePlayer();
    ui.backdrop = null;
    navigate("/", { replace: true });
  });
  // Other devices of the viewer's can play on this one while they're the one watching.
  createEffect(() => {
    if (app.phase === "app") onCleanup(startRemote());
  });
  // And a phone can set it up, until someone's signed in.
  startSetUpReceiver();
  const [changeServerFrom, setChangeServerFrom] = createSignal<typeof app.phase>();
  const requestChangeServer = () => {
    if (listAccounts().length) setChangeServerFrom(app.phase);
    else changeServer();
    return true;
  };
  createEffect(() => {
    if (changeServerFrom() !== app.phase) setChangeServerFrom(undefined);
  });
  return (
    // Whatever nothing else took: Home's navigation, or a screen with none, like signing in.
    // Returning false too, so tvOS's system takes the press where there's no `exit`.
    <view x={originX} y={originY} width={SCREEN.width} height={SCREEN.height} onBack={() => { host.exit?.(); return false; }}>
      {/* Hidden rather than unmounted under the player: Back lands on the same card. */}
      {/* Back at once on leaving: the veil over it lifts instead. */}
      <ChangeServerContext.Provider value={requestChangeServer}>
        <view width={SCREEN.width} height={SCREEN.height} transition={richMotion() && player.current ? { alpha: theater.dim } : undefined} alpha={player.current ? 0 : 1} forwardFocus={1}>
          <Backdrop />
          <Switch>
            <Match when={app.phase === "app"}>{props.children}</Match>
            <Match when={app.phase === "connect"}><Connect /></Match>
            <Match when={app.phase === "profiles"}><Profiles /></Match>
            <Match when={app.phase === "auth"}><Login /></Match>
            <Match when={app.phase === "setup"}><Setup /></Match>
            <Match when={app.phase === "error"}>
              <State autofocus kind="error" title="The server is out of reach" message={app.error} action={start} offerChangeServer />
            </Match>
            <Match when={app.phase === "boot"}>
              <BrandMark x={SCREEN.width / 2 - 56} y={SCREEN.height / 2 - 56} size={112} />
            </Match>
          </Switch>
        </view>
      </ChangeServerContext.Provider>
      <Show when={player.current}>{(current) => <Player playback={current()} />}</Show>
      {/* Leaving playback: over the video and the controls, then lifting off the page. On the quad, for its zIndex to draw over text. */}
      <view width={SCREEN.width} height={SCREEN.height} zIndex={130} color={0x000000ff} transition={{ alpha: player.veiled ? theater.out : theater.up }} alpha={player.veiled ? 1 : 0} skipFocus />
      <Toaster />
      <Show when={changeServerFrom()}>
        <Sheet
          title={`Leave ${app.server?.name ?? "this server"}?`}
          choices={[
            { value: "stay", label: "Stay" },
            { value: "change", label: "Change server", hint: listAccounts().length > 1 ? `Signs all ${listAccounts().length} people out of this TV` : "Signs you out of this TV" },
          ]}
          value=""
          onPick={(value) => { setChangeServerFrom(undefined); if (value === "change") changeServer(); }}
          onClose={() => setChangeServerFrom(undefined)}
        />
      </Show>
    </view>
  );
}
