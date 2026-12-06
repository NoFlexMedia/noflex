// SPDX-License-Identifier: AGPL-3.0-only
//
// First launch: the web client is served by its server, a TV has to be told where it is.

import { createSignal, Show } from "solid-js";
import { host } from "$lib/host.js";
import { connect } from "$lib/session.js";
import { addressShortcuts } from "$lib/shortcuts.js";
import { attempt } from "$lib/ui.js";
import { color, SCREEN, STAGE, type, weight } from "../theme.js";
import BrandMark from "$components/BrandMark.js";
import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH, SHORTCUTS_HEIGHT } from "$components/Keyboard.js";
import TextField from "$components/TextField.js";

const LEFT = 140;
const FIELD = 720;

export default function Connect() {
  const [address, setAddress] = createSignal("");
  const [caret, setCaret] = createSignal(0);
  const [busy, setBusy] = createSignal(false);

  const submit = async () => {
    if (busy() || !address().trim()) return;
    setBusy(true);
    await attempt(() => connect(address()));
    setBusy(false);
  };

  return (
    <view y={STAGE.y} width={SCREEN.width} height={STAGE.height} forwardFocus={4}>
      <BrandMark x={LEFT} y={200} size={96} />
      <text x={LEFT} y={330} fontSize={type.heading} fontWeight={weight.bold}>Find your server</text>
      <text x={LEFT} y={416} width={FIELD} contain="width" lineHeight={42} fontSize={type.body} color={color.text2}>The address you use to reach NoFlex from a browser. The port is 28793 unless you say otherwise.</text>
      <TextField x={LEFT} y={540} width={FIELD} height={88} fontSize={type.lead} value={address()} caret={caret()} placeholder={busy() ? "Looking…" : "192.168.1.20 or noflex.example.com"} active skipFocus />
      <Show when={host.awaitSetUp}>
        <text x={LEFT} y={672} width={FIELD} contain="width" lineHeight={38} fontSize={type.caption} color={color.text3}>Or skip the typing: on a phone signed in to NoFlex, open Devices in your account and choose this TV under TVs nearby.</text>
      </Show>
      <Keyboard
        autofocus
        x={SCREEN.width - KEYBOARD_WIDTH - 120}
        y={(STAGE.height - KEYBOARD_HEIGHT - SHORTCUTS_HEIGHT) / 2}
        value={address()}
        onChange={setAddress}
        onCaret={setCaret}
        shortcuts={addressShortcuts(address())}
        submitLabel="Connect"
        onSubmit={submit}
      />
    </view>
  );
}
