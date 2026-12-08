<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  // Signing in replaces this page, but Back should still land on the tile that opened it.
  let chosen = 0;
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { Column, Row, View } from "svelte-tv-native";
  import BrandMark from "$components/BrandMark.svelte";
  import ChangeServerButton from "$components/ChangeServerButton.svelte";
  import Icon from "$components/Icon.svelte";
  import ProfileAvatar from "$components/ProfileAvatar.svelte";
  import ProfileTile from "$components/ProfileTile.svelte";
  import PinPad, { PIN_MIN, PIN_PAD_HEIGHT, PIN_PAD_WIDTH } from "$components/keyboard/PinPad.svelte";
  import { addProfile, app, chooseProfile, PinRefused, rejoin } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import type { Profile } from "$lib/types.js";
  import { attempt } from "$lib/ui.svelte.js";
  import { opening } from "$lib/opening.svelte.js";
  import { expoOut } from "svelte/easing";
  import type { ElementNode } from "svelte-tv-native";
  import type { SceneTransitionConfig } from "svelte-tv-native/transition";
  import { color, richMotion, rolloutTiming, SCREEN, STAGE, type, weight } from "../theme.js";

  const EDGE = 140;
  const TILE_WIDTH = 260;
  const GAP = 36;
  const DOT = 26;
  const DOT_GAP = 22;
  let selected = $state(untrack(() => Math.min(chosen, app.profiles.length)));
  const rowWidth = $derived(Math.min((app.profiles.length + 1) * TILE_WIDTH + app.profiles.length * GAP, SCREEN.width - EDGE * 2));
  let asking = $state.raw<Profile | null>(null);
  let pin = $state("");
  const slots = $derived(Math.max(PIN_MIN, pin.length));
  const dotsWidth = $derived(slots * DOT + (slots - 1) * DOT_GAP);
  let busy = $state(false);
  let problem = $state("");

  // The people rise into place one after another, once the opening mark has nearly landed.
  const settleAfter = opening.landing === "profiles" ? 420 : 0;
  function rise(node: ElementNode, step: number): SceneTransitionConfig {
    if (!richMotion()) return {};
    return {
      delay: settleAfter + Math.min(step, rolloutTiming.cap + 2) * 70, duration: 560, easing: expoOut,
      hidden: { y: (node.y ?? 0) + 40, alpha: 0, scale: 0.94 },
    };
  }

  function choose(profile: Profile, index: number) {
    if (busy) return;
    selected = chosen = index;
    if (profile.signedOut) { rejoin(profile); return; }
    if (profile.hasPin) {
      asking = profile;
      problem = "";
      pin = "";
      return;
    }
    busy = true;
    void attempt(() => chooseProfile(profile.id)).finally(() => { busy = false; });
  }

  function back() {
    if (busy) return true;
    if (!asking) return false;
    pin = "";
    asking = null;
    return true;
  }

  async function unlock() {
    if (!asking || busy || pin.length < PIN_MIN) return;
    busy = true;
    problem = "";
    try {
      await chooseProfile(asking.id, pin);
      pin = "";
      asking = null;
    } catch (cause) {
      if (cause instanceof PinRefused) {
        pin = "";
        if (cause.final) asking = null;
      }
      problem = cause instanceof Error ? cause.message : String(cause);
    } finally {
      busy = false;
    }
  }
</script>

<View y={STAGE.y} width={SCREEN.width} height={STAGE.height} forwardFocus={0} onBack={back}>
  {#if asking}
    <PinPad id="profile-pin" autofocus x={(SCREEN.width - PIN_PAD_WIDTH) / 2} y={SCREEN.height - PIN_PAD_HEIGHT - 110}
      value={pin} onChange={(value) => { if (!busy) { pin = value; problem = ""; } }} onSubmit={() => void unlock()} />
    <view x={(SCREEN.width - 140) / 2} y={90} width={140} height={140} skipFocus><ProfileAvatar size={140} name={asking.name} url={asking.avatarUrl} /></view>
    <text y={256} width={SCREEN.width} contain="width" maxLines={1} textAlign="center" fontSize={type.title} fontWeight={weight.bold}>{`Enter ${asking.name}’s PIN`}</text>
    <view x={(SCREEN.width - dotsWidth) / 2} y={344} width={dotsWidth} height={DOT} display="flex" gap={DOT_GAP}
      announce={`${pin.length} digits entered`} skipFocus>
      {#each Array(slots) as _, index (index)}
        <view width={DOT} height={DOT} borderRadius={DOT / 2} color={index < pin.length ? color.accent : color.surface3} />
      {/each}
    </view>
    <text y={400} width={SCREEN.width} contain="width" maxLines={1} textAlign="center" fontSize={type.caption} fontWeight={weight.semibold}
      color={problem ? color.danger : color.text3}>{problem || (busy ? "Checking…" : "Back returns to who’s watching")}</text>
  {:else}
  <Column x={EDGE} y={400} width={SCREEN.width - 2 * EDGE} height={440} gap={22} scroll="none">
    <Row x={(SCREEN.width - rowWidth) / 2 - EDGE} width={rowWidth} height={330} gap={GAP} {selected} scroll="auto">
      {#each app.profiles as profile, index (profile.id)}
        <view width={260} height={330} forwardFocus={0} in:rise|global={index}>
          <ProfileTile label={profile.name} caption={profile.signedOut ? "Sign in again" : ""} locked={!profile.signedOut && profile.hasPin} autofocus={index === selected} onPress={() => choose(profile, index)}>
            <ProfileAvatar size={200} name={profile.name} url={profile.avatarUrl} dim={profile.signedOut} />
          </ProfileTile>
        </view>
      {/each}
      <view width={260} height={330} forwardFocus={0} in:rise|global={app.profiles.length}>
        <ProfileTile label="Add someone" autofocus={selected === app.profiles.length} onPress={() => { if (!busy) { chosen = app.profiles.length; addProfile(); } }}>
          <view width={200} height={200} borderRadius={100} color={color.surface2} border={{ width: 2, color: color.lineStrong }}>
            <Icon name="plus" size={72} x={64} y={64} color={color.text2} />
          </view>
        </ProfileTile>
      </view>
    </Row>
    <Row x={(SCREEN.width - 340) / 2 - EDGE} width={340} height={76} scroll="none">
      <ChangeServerButton width={340} disabled={busy} />
    </Row>
  </Column>
  <view x={(SCREEN.width - 72) / 2} y={96} width={72} height={72} skipFocus><BrandMark size={72} spot="profiles" /></view>
  <text y={204} width={SCREEN.width} contain="width" textAlign="center" fontSize={type.heading} fontWeight={weight.bold}>Who’s watching?</text>
  {#if app.authError}
    <text x={EDGE} y={300} width={SCREEN.width - 2 * EDGE} contain="width" maxLines={2} textAlign="center" fontSize={type.caption} color={color.danger}>{app.authError}</text>
  {/if}
  <text x={EDGE} y={860} width={SCREEN.width - 2 * EDGE} contain="width" textAlign="center" fontSize={22} color={color.text3}>A profile with a PIN asks for it here. Set yours under Profile, in the web client or the apps.</text>
  <text x={EDGE} y={960} width={SCREEN.width - 2 * EDGE} contain="width" maxLines={1} textAlign="center" fontSize={22} color={color.text3}>{app.server?.name ? `${app.server.name} · ${serverOrigin() ?? ""}` : serverOrigin() ?? ""}</text>
  {/if}
</View>
