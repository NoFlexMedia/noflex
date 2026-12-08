<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, Row, View, type ElementNode } from "svelte-tv-native";
  import AuthQr from "$components/AuthQr.svelte";
  import BrandMark from "$components/BrandMark.svelte";
  import Button from "$components/Button.svelte";
  import ChangeServerButton from "$components/ChangeServerButton.svelte";
  import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import KeyRow from "$components/keyboard/KeyRow.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import { host } from "$lib/host.js";
  import { isConnectionError } from "$lib/graphql.svelte.js";
  import { app, checkDeviceCode, leaveSignIn, removeProfile, requestDeviceCode, signIn } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { color, radius, SCREEN, STAGE, type, weight } from "../theme.js";

  const LEFT = 140;
  const FIELD = 720;
  const POLL_MS = 3000;
  const CODE_LIFE_MS = 10 * 60 * 1000;
  const ROUNDS = 3;
  const CODE_LENGTH = 6;
  const CELL = { width: 112, height: 144, gap: 14 };
  const GUIDE_X = LEFT + (CELL.width + CELL.gap) * CODE_LENGTH + 80;
  const GUIDE_WIDTH = SCREEN.width - LEFT - GUIDE_X;
  const REVEAL = 76;
  type Field = "username" | "password";

  let usePassword = $state(false);
  let code = $state("");
  let problem = $state("");
  let series = $state(0);
  let username = $state("");
  let password = $state("");
  let active = $state<Field>("username");
  let caret = $state<number>();
  let focused = $state<Field>();
  let reveal = $state(false);
  let busy = $state(false);
  let keyboard = $state.raw<Keyboard>();
  const fieldNodes: Partial<Record<Field, ElementNode>> = {};

  const heading = $derived(app.rejoining ? "Sign in again" : app.profiles.length ? "Add someone" : "Sign in");
  const origin = $derived.by(() => { void app.server; return serverOrigin() ?? ""; });
  const approveUrl = $derived(`${origin}/account?tab=devices`);
  const cells = $derived(Array.from({ length: CODE_LENGTH }, (_, index) => code[index] ?? ""));

  $effect(() => {
    const run = series;
    if (usePassword || app.phase !== "auth") return;
    const server = origin;
    const rejoining = app.rejoining?.id;
    let disposed = false;
    let round = 0;
    let nextPoll: ReturnType<typeof setTimeout> | undefined;
    let renew: ReturnType<typeof setTimeout> | undefined;
    let issued = 0;
    const current = (generation: number) => !disposed && generation === issued && series === run && !usePassword
      && app.phase === "auth" && app.rejoining?.id === rejoining && (serverOrigin() ?? "") === server;

    async function issue() {
      const generation = ++issued;
      clearTimeout(nextPoll);
      code = "";
      problem = "";
      try {
        const info = await requestDeviceCode();
        if (!current(generation)) return;
        code = info.code;
        async function poll() {
          if (!current(generation)) return;
          // A blip doesn't matter: the code outlives it, and the next poll asks again.
          const approved = await checkDeviceCode(info.code, () => current(generation)).catch(() => false);
          if (!approved && current(generation)) nextPoll = setTimeout(poll, POLL_MS);
        }
        nextPoll = setTimeout(poll, POLL_MS);
        // TV clocks are often wrong; an implausible expiry means the code’s whole life.
        const left = Date.parse(info.expiresAt) - Date.now();
        renew = setTimeout(() => {
          if (!current(generation)) return;
          if (++round < ROUNDS) { void issue(); return; }
          issued++;
          clearTimeout(nextPoll);
          code = "";
          problem = "That code expired. Choose New code when you’re ready.";
        }, left > 0 && left <= CODE_LIFE_MS ? left : CODE_LIFE_MS);
      } catch (cause) {
        if (current(generation)) problem = cause instanceof Error ? cause.message : String(cause);
      }
    }

    void issue();
    return () => { disposed = true; clearTimeout(nextPoll); clearTimeout(renew); };
  });

  function back() {
    if (busy) return true;
    if (!usePassword) return leaveSignIn();
    usePassword = false;
    active = "username";
    reveal = false;
    password = "";
    return true;
  }

  function edit(field: Field) {
    if (!busy) { active = field; keyboard?.focus(); }
    return true;
  }

  function toFields() {
    const field = fieldNodes[active];
    if (!field) return false;
    field.setFocus();
    return true;
  }

  async function submit() {
    if (busy) return;
    if (!username) { edit("username"); return; }
    if (!password && active === "username") { edit("password"); return; }
    if (!password) return;
    busy = true;
    try { await attempt(() => signIn(username, password)); }
    finally { busy = false; }
  }
</script>

{#snippet leave()}
  {#if app.profiles.length}
    <Button width={330} height={76} icon="user-switch" label="Who’s watching" onPress={() => { leaveSignIn(); }} />
  {/if}
  {#if !app.profiles.length || isConnectionError(problem)}
    <ChangeServerButton />
  {/if}
  {#if app.rejoining}
    <Button width={360} height={76} icon="user-minus" label={`Remove ${app.rejoining.name}`} onPress={() => { if (app.rejoining) removeProfile(app.rejoining.id); }} />
  {/if}
{/snippet}

{#snippet field(name: Field, label: string, width: number, value: string, secret = false)}
  <view id={`login-${name}`} {width} height={112} announce={label} onEnter={() => edit(name)}
    ref={(node: ElementNode) => { fieldNodes[name] = node; }}
    onFocusChanged={(has) => {
      if (has) {
        focused = name;
        if (!busy) active = name;
      } else if (focused === name) focused = undefined;
    }}>
    <text fontSize={type.caption} fontWeight={weight.semibold} color={focused === name ? color.text : color.text2}>{label}</text>
    <TextField y={36} {width} height={76} {value} {secret} active={active === name} focused={focused === name}
      caret={active === name ? caret : undefined} />
  </view>
{/snippet}

<view y={STAGE.y} width={SCREEN.width} height={STAGE.height} forwardFocus={0} onBack={back}>
  {#if usePassword}
    <View width={SCREEN.width} height={STAGE.height} forwardFocus={1} onCaptureKey={(event) => keyboard?.captureKey(event)}>
      <Column x={LEFT} y={400} width={FIELD} height={520} gap={24} scroll="none" onRight={() => { keyboard?.focus(); return true; }}>
        {@render field("username", "Username", FIELD, username)}
        <KeyRow width={FIELD} height={112} gap={20} alignItems="flexEnd">
          {@render field("password", "Password", FIELD - REVEAL - 20, password, !reveal)}
          <Button width={REVEAL} height={REVEAL} icon={reveal ? "eye-slash" : "eye"} iconOnly label={reveal ? "Hide password" : "Show password"}
            disabled={busy} onPress={() => { reveal = !reveal; }} />
        </KeyRow>
        <KeyRow width={FIELD} height={80} gap={20}>
          <Button icon="television" label="Use a code instead" disabled={busy} onPress={back} />
          {#if app.profiles.length}
            <Button icon="user-switch" label="Who’s watching" disabled={busy} onPress={() => { leaveSignIn(); }} />
          {:else}
            <ChangeServerButton disabled={busy} />
          {/if}
        </KeyRow>
      </Column>
      <Keyboard bind:this={keyboard} id="login-keys" autofocus x={SCREEN.width - KEYBOARD_WIDTH - 120} y={(STAGE.height - KEYBOARD_HEIGHT) / 2}
        input={active === "password" ? "password" : "text"} value={active === "username" ? username : password} disabled={busy}
        onChange={(value) => { if (active === "username") username = value; else password = value; }} onCaret={(index) => { caret = index; }}
        onLeft={toFields} submitLabel={busy ? "Signing in…" : active === "username" ? "Next" : "Sign in"}
        onSubmit={() => void submit()} onTab={() => edit(active === "username" ? "password" : "username")} />
    </View>
  {:else}
    <view width={SCREEN.width} height={STAGE.height} forwardFocus={0}>
      <Row x={LEFT} y={850} width={SCREEN.width - 2 * LEFT} height={76} gap={20} scroll="none" forwardFocus={0}>
        <Button width={440} height={76} primary autofocus icon="lock-key" label="Use a password instead" onPress={() => { usePassword = true; }} />
        <Button width={240} height={76} icon="arrow-clockwise" label="New code" onPress={() => { series += 1; }} />
        {@render leave()}
      </Row>
      {#each cells as letter, index}
        <view x={LEFT + index * (CELL.width + CELL.gap)} y={400} width={CELL.width} height={CELL.height} borderRadius={radius.m} color={color.surface2} border={{ width: 2, color: color.lineStrong }} skipFocus>
          <text width={CELL.width} height={CELL.height} lineHeight={CELL.height} contain="both" textAlign="center" fontSize={type.display} fontWeight={weight.bold}>{letter}</text>
        </view>
      {/each}
      <text x={LEFT} y={572} width={GUIDE_X - LEFT - 40} contain="width" maxLines={2} fontSize={type.caption} fontWeight={weight.semibold} color={problem ? color.danger : color.text2}>{problem || (code ? "Waiting for you to approve it" : "Getting a code…")}</text>
      <text x={LEFT} y={640} width={CELL.width * CODE_LENGTH} contain="width" lineHeight={38} fontSize={type.caption} color={color.text3}>This TV signs in by itself as soon as you do.</text>
      <view x={GUIDE_X} y={400} width={GUIDE_WIDTH} height={420} skipFocus>
        <text fontSize={type.lead} fontWeight={weight.semibold}>On a phone or computer</text>
        <text y={64} width={GUIDE_WIDTH - 312} contain="width" lineHeight={42} fontSize={type.caption} color={color.text2}>{host.awaitSetUp ? "Open NoFlex where you’re already signed in and go to Devices in your account. Choose this TV under TVs nearby, or enter this code under Link a device." : "Open NoFlex where you’re already signed in, go to Devices in your account, and enter this code under Link a device."}</text>
        <text y={314} fontSize={type.caption} color={color.text3}>Or in a browser, go to</text>
        <text y={354} width={GUIDE_WIDTH} contain="width" maxLines={2} lineHeight={36} fontSize={type.caption} fontWeight={weight.semibold}>{approveUrl}</text>
        {#if code}
          <view x={GUIDE_WIDTH - 264} width={264} height={264} skipFocus><AuthQr size={264} url={`${approveUrl}&code=${encodeURIComponent(code)}`} /></view>
          <text x={GUIDE_WIDTH - 264} y={274} width={264} contain="width" textAlign="center" fontSize={22} color={color.text3}>Scan to fill the code in</text>
        {/if}
      </view>
    </view>
  {/if}
  <view x={LEFT} y={110} width={80} height={80} skipFocus><BrandMark size={80} /></view>
  <text x={LEFT} y={214} fontSize={type.heading} fontWeight={weight.bold}>{heading}</text>
  <text x={LEFT} y={290} width={FIELD} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{app.server?.name ? `${app.server.name} · ${origin}` : origin}</text>
  {#if app.authError || app.rejoining}
    <text x={LEFT} y={330} width={SCREEN.width - 2 * LEFT} contain="width" maxLines={2} fontSize={type.caption} color={app.authError ? color.danger : color.text2}>{app.authError || `${app.rejoining?.name} was signed out here. Sign in as them to bring their profile back.`}</text>
  {/if}
</view>
