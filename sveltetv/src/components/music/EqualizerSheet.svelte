<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row, View } from "svelte-tv-native";
  import { BANDS, normalize, PRESETS, presetOf, RANGE_DB, response, logFrequencies, type Equalizer } from "$music/eq";
  import { applySettings } from "$lib/music/engine.svelte.js";
  import { musicSettings } from "$lib/music/settings.svelte.js";
  import Button from "$components/Button.svelte";
  import Sheet from "$components/Sheet.svelte";
  import Spectrum from "./Spectrum.svelte";
  import { color, motion, radius, richMotion, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";

  /**
   * The equalizer (DESIGN.md Music): ten sliders with the preamp beside them,
   * and the curve they make drawn behind. Left and Right pick a slider, Up
   * and Down move it a decibel, and the curve bends as it goes. Behind the
   * curve, the spectrum of what's playing moves where it can be measured.
   */
  let { onDismiss }: { onDismiss: () => void } = $props();
  const eq = $derived(musicSettings.current.equalizer);
  const WIDTH = SHEET_WIDTH - 2 * SHEET_PAD;
  const SLIDERS = BANDS.length + 1;
  const GAP = 10;
  const SLIDER = (WIDTH - GAP * (SLIDERS - 1)) / SLIDERS;
  const HEIGHT = 420;
  const MID = HEIGHT / 2;
  const scale = (db: number) => (db / RANGE_DB) * (MID - 16);
  const preset = $derived(presetOf(eq.gains));
  // Fine enough to read as a curve; each point springs to its place when a preset or reset moves it.
  const POINTS = 72;
  const curve = $derived(response({ ...eq, enabled: true }, logFrequencies(POINTS)));
  const STEP = WIDTH / POINTS;
  const bend = { y: motion.spring, height: motion.spring };

  function change(next: Partial<Equalizer>) {
    musicSettings.update({ equalizer: normalize({ ...eq, ...next }) });
    applySettings();
  }
  function nudge(index: number, by: number) {
    if (index === BANDS.length) change({ preampDb: eq.preampDb + by, enabled: true });
    else change({ gains: eq.gains.map((gain, at) => (at === index ? gain + by : gain)), enabled: true });
  }
  const label = (hz: number) => (hz >= 1000 ? `${hz / 1000}k` : String(hz));
  const valueOf = (index: number) => (index === BANDS.length ? eq.preampDb : eq.gains[index] ?? 0);
  const signed = (db: number) => `${db > 0 ? "+" : db < 0 ? "−" : ""}${Math.abs(Math.round(db))}`;
  let focused = $state<number | null>(null);
  // Presets and resets spring the sliders as they do the curve; a nudge just follows.
  const slide = { y: motion.spring, height: motion.spring };
</script>

<Sheet title="Equalizer" subtitle={eq.enabled ? `${preset?.label ?? "Custom"} · Left or Right picks a band, Up or Down moves it` : "Off: music plays as it is"} page="eq" {onDismiss}>
  <Row width={WIDTH} height={64} gap={12} scroll="auto">
    <Button id="eq-enabled" label={eq.enabled ? "On" : "Off"} primary={eq.enabled} onPress={() => change({ enabled: !eq.enabled })} />
    {#each PRESETS as item (item.id)}
      <Button id={`eq-${item.id}`} label={item.label} quiet={preset?.id !== item.id} onPress={() => change({ gains: [...item.gains], enabled: true })} />
    {/each}
  </Row>
  <view width={WIDTH} height={HEIGHT + 60} forwardFocus={0}>
    <!-- First, so the wrapper's focus lands on the sliders; drawn over the curve. -->
    <Row width={WIDTH} height={HEIGHT} gap={GAP} scroll="none" selected={0} zIndex={2}>
      {#each Array(SLIDERS) as _, index (index)}
        {@const db = valueOf(index)}
        {@const on = focused === index}
        <View id={`eq-band-${index}`} width={SLIDER} height={HEIGHT} borderRadius={radius.s} color={on ? color.surface3 : color.clear}
          announce={`${index === BANDS.length ? "Preamp" : `${label(BANDS[index]!)} hertz`}, ${signed(db)} decibels`}
          onFocusChanged={(has) => { if (has) focused = index; else if (focused === index) focused = null; }}
          onUp={() => { nudge(index, 1); return true; }} onDown={() => { nudge(index, -1); return true; }}>
          <view x={SLIDER / 2 - 3} y={16} width={6} height={HEIGHT - 32} borderRadius={3} color={color.surface3} skipFocus />
          <view x={SLIDER / 2 - 3} y={db >= 0 ? MID - scale(db) : MID} width={6} height={Math.abs(scale(db))} borderRadius={3}
            color={eq.enabled ? color.accent : color.text3} transition={richMotion() ? slide : undefined} skipFocus />
          <view x={SLIDER / 2 - 14} y={MID - scale(db) - 14} width={28} height={28} borderRadius={14} color={on ? color.light : eq.enabled ? color.accent : color.text3}
            transition={richMotion() ? { y: motion.spring } : undefined} skipFocus />
        </View>
      {/each}
    </Row>
    <view width={WIDTH} height={HEIGHT} zIndex={0} skipFocus>
      <Spectrum width={WIDTH} height={HEIGHT} tint={0xffffff14} />
    </view>
    <!-- The curve the sliders make, behind them. -->
    <view width={WIDTH} height={HEIGHT} zIndex={1} skipFocus>
      {#each curve as db, index (index)}
        <view x={index * STEP} y={MID - Math.max(0, scale(db))} width={STEP + 0.5} height={Math.max(2, Math.abs(scale(db)))}
          color={eq.enabled ? color.accentSoft : color.surface2} transition={richMotion() ? bend : undefined} />
        <!-- The curve itself: a short stroke at each point's height. -->
        <view x={index * STEP} y={MID - scale(db) - 2} width={STEP + 0.5} height={4}
          color={eq.enabled ? color.accent : color.text3} transition={richMotion() ? { y: motion.spring } : undefined} />
      {/each}
      <view y={MID} width={WIDTH} height={2} color={color.line} />
    </view>
    {#each Array(SLIDERS) as _, index (index)}
      <text x={index * (SLIDER + GAP)} y={HEIGHT + 8} width={SLIDER} contain="width" textAlign="center" fontSize={20}
        fontWeight={focused === index ? weight.semibold : weight.regular} color={focused === index ? color.text : color.text3}>
        {focused === index ? signed(valueOf(index)) : index === BANDS.length ? "Pre" : label(BANDS[index]!)}
      </text>
    {/each}
  </view>
</Sheet>
