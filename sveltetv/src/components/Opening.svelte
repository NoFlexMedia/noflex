<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { Text, View } from "svelte-tv-native";
  import { endPageSplash, opening, type MarkSpot } from "$lib/opening.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import { AMBIENT, color, duration, ease, gradient, richMotion, SCREEN, STAGE, toward, type, weight } from "$theme";
  import brand from "../../../web/static/favicon.svg?vector";

  // The size and centre styles.css and the Android host draw the mark at, so the
  // scene takes it over without a jump.
  const MARK = 128;
  const WORD_X = MARK * 1.28;
  const LOCKUP = MARK * 3.1;
  const centre = { x: (SCREEN.width - MARK) / 2, y: (SCREEN.height - MARK) / 2 };
  // Where each first screen draws its own mark: its centre and size.
  const SPOTS: Record<MarkSpot, { x: number; y: number; size: number }> = {
    nav: { x: 28 + 28, y: 44 + 28, size: 56 },
    profiles: { x: SCREEN.width / 2, y: STAGE.y + 96 + 36, size: 72 },
  };
  const rich = richMotion();
  const FLIGHT = rich ? 760 : 0;
  const ambient = gradient([((AMBIENT & 0xffffff00) | 0x33) >>> 0, (AMBIENT & 0xffffff00) >>> 0], toward.down);

  let { afterSceneDraw }: { afterSceneDraw: (show: () => void) => void | (() => void) } = $props();
  let stage = $state<"centre" | "lockup" | "leaving">("centre");
  let spot = $state<MarkSpot>();
  /** The server a slow start is waiting on, once start() has chosen it. */
  let slow = $state("");
  let done = $state(false);
  let markReady = $state(false);
  let handoffQueued = false;
  let destroyed = false;
  let cancelHandoff: void | (() => void);
  const timers: ReturnType<typeof setTimeout>[] = [];
  const later = (ms: number, run: () => void) => { timers.push(setTimeout(run, ms)); };

  function handoff() {
    if (handoffQueued || destroyed) return;
    handoffQueued = true;
    cancelHandoff = afterSceneDraw(() => {
      if (destroyed) return;
      endPageSplash();
      markReady = true;
      // A quick start flies straight from the centre; a slower one names itself.
      later(rich ? 200 : 0, () => { if (stage === "centre") stage = "lockup"; });
    });
  }

  onMount(() => {
    later(1600, () => { if (stage !== "leaving") slow = (serverOrigin() ?? "").replace(/^\w+:\/\//, "").replace(/\/.*$/, ""); });
  });
  onDestroy(() => {
    destroyed = true;
    cancelHandoff?.();
    timers.forEach(clearTimeout);
    opening.landing = undefined;
    endPageSplash();
  });

  $effect(() => {
    if (!markReady || app.phase === "boot" || stage === "leaving") return;
    spot = app.phase === "app" ? "nav" : app.phase === "profiles" ? "profiles" : undefined;
    opening.landing = spot;
    stage = "leaving";
    // The page's own mark shows the moment this one reaches it.
    later(FLIGHT, () => { opening.landing = undefined; done = true; });
  });

  const landing = $derived(spot ? SPOTS[spot] : undefined);
  const mark = $derived(stage === "leaving" && landing
    ? { x: landing.x - MARK / 2, y: landing.y - MARK / 2, scale: landing.size / MARK }
    : { x: stage === "lockup" || stage === "leaving" ? (SCREEN.width - LOCKUP) / 2 : centre.x, y: centre.y, scale: 1 });
  const fly = { duration: FLIGHT, easing: ease.inOut };
  const settle = { duration: duration.slow, easing: ease.out };
  const fade = { duration: duration.base, easing: ease.out };
</script>

{#if !done}
  <View width={SCREEN.width} height={SCREEN.height} zIndex={110} skipFocus>
    <!-- The empty backdrop's look, lifted as the first screen comes up behind it. -->
    <View width={SCREEN.width} height={SCREEN.height} alpha={stage === "leaving" ? 0 : 1}
      transition={rich ? { alpha: { duration: FLIGHT * 0.75, easing: ease.out, delay: 80 } } : undefined}>
      <View width={SCREEN.width} height={SCREEN.height} color={color.bg} />
      <View width={SCREEN.width} height={SCREEN.height / 1.6} linearGradient={ambient} />
      <Text y={centre.y + MARK + 72} width={SCREEN.width} contain="width" maxLines={1} textAlign="center"
        fontSize={type.caption} fontWeight={weight.semibold} color={color.text3}
        alpha={slow && stage !== "leaving" ? 1 : 0} transition={rich ? { alpha: fade } : undefined}>{slow ? `Reaching ${slow}…` : ""}</Text>
    </View>
    <!-- Set the flight transition before its targets so y and scale animate instead of snapping. -->
    <View transition={rich ? stage === "leaving" ? { x: fly, y: fly, scale: fly, alpha: fade } : { x: settle } : undefined}
      x={mark.x} y={mark.y} width={MARK} height={MARK} scale={mark.scale} vector={brand}
      onEvent={{ loaded: handoff, failed: handoff }}
      alpha={stage === "leaving" && !landing ? 0 : 1} />
    <Text x={mark.x + WORD_X + (stage === "lockup" ? 0 : -28)} y={centre.y} height={MARK} lineHeight={MARK}
      fontSize={MARK * 0.57} fontWeight={weight.bold} color={color.text}
      alpha={stage === "lockup" ? 1 : 0}
      transition={rich ? { x: settle, alpha: stage === "leaving" ? { duration: duration.fast, easing: ease.out } : fade } : undefined}>NoFlex</Text>
  </View>
{/if}
