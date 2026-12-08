<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row, View } from "svelte-tv-native";
  import BrandMark from "$components/BrandMark.svelte";
  import Button from "$components/Button.svelte";
  import ChangeServerButton from "$components/ChangeServerButton.svelte";
  import HandOff from "$components/HandOff.svelte";
  import Message from "$components/Message.svelte";
  import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH, SHORTCUTS_HEIGHT } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import { host } from "$lib/host.js";
  import { app, checkSetup, connect, start } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import { attempt, poll } from "$lib/ui.svelte.js";
  import { color, PAGE_WIDTH, SCREEN, STAGE, type, weight } from "../theme.js";

  const LEFT = 140;
  const FIELD = 720;
  let address = $state("");
  let caret = $state(0);
  let keyboard = $state.raw<Keyboard>();
  let busy = $state(false);
  let checking = false;

  async function check() {
    if (checking || app.phase !== "setup") return;
    checking = true;
    try { await checkSetup(); }
    finally { checking = false; }
  }

  $effect(() => {
    if (app.phase !== "connect") address = "";
    if (app.phase === "setup") return poll(() => void check(), 5000);
  });

  async function submit() {
    if (busy || !address.trim() || app.phase !== "connect") return;
    busy = true;
    try { await attempt(() => connect(address)); }
    finally { busy = false; }
  }
</script>

{#if app.phase === "connect"}
  <View y={STAGE.y} width={SCREEN.width} height={STAGE.height} forwardFocus={0} onCaptureKey={(event) => keyboard?.captureKey(event)}>
    <Keyboard bind:this={keyboard} id="connect-keys" autofocus x={SCREEN.width - KEYBOARD_WIDTH - 120}
      y={(STAGE.height - KEYBOARD_HEIGHT - SHORTCUTS_HEIGHT) / 2} input="url" value={address} disabled={busy}
      onChange={(value) => { address = value; }} onCaret={(index) => { caret = index; }}
      submitLabel={busy ? "Looking…" : "Connect"} onSubmit={() => void submit()} />
    <view x={LEFT} y={200} width={96} height={96} skipFocus><BrandMark size={96} /></view>
    <text x={LEFT} y={330} fontSize={type.heading} fontWeight={weight.bold}>Find your server</text>
    <text x={LEFT} y={416} width={FIELD} contain="width" lineHeight={42} fontSize={type.body} color={color.text2}>The address you use to reach NoFlex from a browser. The port is 28793 unless you say otherwise.</text>
    <TextField x={LEFT} y={540} width={FIELD} height={88} fontSize={type.lead} value={address} {caret}
      placeholder="192.168.1.20 or noflex.example.com" active />
    {#if host.awaitSetUp}
      <text x={LEFT} y={672} width={FIELD} contain="width" lineHeight={38} fontSize={type.caption} color={color.text3}>Or skip the typing: on a phone signed in to NoFlex, open Devices in your account and choose this TV under TVs nearby.</text>
    {/if}
  </View>
{:else if app.phase === "boot"}
  <view width={SCREEN.width} height={SCREEN.height} skipFocus>
    <view x={(SCREEN.width - 112) / 2} y={(SCREEN.height - 112) / 2} width={112} height={112}><BrandMark size={112} /></view>
  </view>
{:else if app.phase === "error"}
  <view width={SCREEN.width} height={SCREEN.height} forwardFocus={0}>
    <Row x={(SCREEN.width - 688) / 2} y={654} width={688} height={76} gap={24} scroll="none" forwardFocus={0}>
      <Button width={324} height={76} primary autofocus label="Try again" onPress={() => void start()} />
      <ChangeServerButton />
    </Row>
    <view x={(SCREEN.width - PAGE_WIDTH) / 2} y={330} width={PAGE_WIDTH} height={300} skipFocus><Message title="The server is out of reach" detail={app.error} /></view>
  </view>
{:else if app.phase === "setup"}
  <view width={SCREEN.width} height={SCREEN.height} forwardFocus={0}>
    <Row x={140} y={850} width={688} height={76} gap={24} scroll="none" forwardFocus={0}>
      <Button width={324} height={76} primary autofocus icon="arrow-clockwise" label="Check now" onPress={() => void check()} />
      <ChangeServerButton />
    </Row>
    <view x={140} y={240} width={SCREEN.width - 280} height={560} skipFocus>
      <HandOff url={`${serverOrigin() ?? ""}/welcome`} title="Set up NoFlex from your phone or computer" detail="This server has no accounts yet. Create the administrator there, then add your media. This screen moves on by itself." />
    </view>
  </view>
{/if}
