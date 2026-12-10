<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  export const VOICE_SIZE = 76;
</script>

<script lang="ts">
  import { onDestroy } from "svelte";
  import { View, type ElementNode } from "svelte-tv-native";
  import { canDictate, claimVoiceKeys, dictation, joinDictated, listen, stopListening } from "$lib/speech.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import Icon from "$components/Icon.svelte";
  import { color, motion, richMotion } from "$theme";

  /**
   * Dictation for a text field (DESIGN.md Voice input), the one way a TV field
   * takes it: a round microphone beside the field. OK listens for one phrase
   * and writes the words in after what was typed as they're heard; OK again
   * stops, and Back drops it, putting back what was typed. While it listens it's the accent, with a ring
   * that swells with the voice and breathes while it's quiet. While `active`
   * (its field is the one being typed in), the remote's search or microphone
   * key does the same. Where nothing recognises speech, nothing is drawn.
   *
   * `onText(text, final)` hears the field's new text; `onFinal(text)` the
   * finished phrase, to act on it (Sonic Sage plays it).
   */
  let { value, onText, onFinal, prompt, active = false, size = VOICE_SIZE, id, x, y, ref, onListening }: {
    value: string; onText: (text: string, final: boolean) => void; onFinal?: (text: string) => void; prompt: string;
    active?: boolean; size?: number; id?: string; x?: number; y?: number; ref?: (node: ElementNode) => void;
    onListening?: (listening: boolean) => void;
  } = $props();

  const me = Symbol("dictation");
  const supported = canDictate();
  const listening = $derived(dictation.owner === me);
  let focused = $state(false);
  let pressed = $state(false);
  let before = "";
  let release: ReturnType<typeof setTimeout> | undefined;

  export function toggle(): void {
    if (listening) { stopListening(); return; }
    before = value;
    listen(me, prompt, heard, (error, dropped) => {
      // Back drops the phrase: the field goes back to what was typed.
      if (dropped) onText(before, false);
      if (error) toast(error, "error");
    });
  }

  function heard(text: string, final: boolean): void {
    const next = joinDictated(before, text);
    onText(next, final);
    if (final && text) onFinal?.(next);
  }

  $effect(() => { onListening?.(listening); });
  $effect(() => { if (active && supported) return claimVoiceKeys(me, toggle); });

  // The ring breathes on a slow step the renderer eases between, never a per-frame
  // animation, and holds still once the phrase is done or motion is asked to stop.
  let breath = $state(0);
  $effect(() => {
    if (!listening || !richMotion()) { breath = 0; return; }
    const timer = setInterval(() => { breath = breath ? 0 : 1; }, 700);
    return () => clearInterval(timer);
  });
  const level = $derived(listening ? dictation.level : 0);
  const BREATHE = { scale: { duration: 700, easing: "ease-in-out" } };
  const FOLLOW = { scale: { duration: 90, easing: "linear" }, alpha: { duration: 90, easing: "linear" } };

  onDestroy(() => {
    clearTimeout(release);
    if (dictation.owner === me) stopListening();
  });

  function press(event: KeyboardEvent): boolean {
    if (event?.repeat) return true;
    pressed = true;
    clearTimeout(release);
    release = setTimeout(() => { pressed = false; }, motion.fast.duration);
    toggle();
    return true;
  }
</script>

{#if supported}
  <View {id} {x} {y} width={size} height={size} ref={(node) => ref?.(node)}
    announce={listening ? "Stop dictation" : `Dictate: ${prompt}`}
    scale={pressed ? 0.92 : focused ? 1.06 : 1} transition={richMotion() ? { scale: motion.spring } : undefined}
    onEnter={press} onEnterRelease={() => { pressed = false; return true; }}
    onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
    {#if listening}
      <view width={size} height={size} scale={1 + breath * 0.08} pivot={0.5} transition={richMotion() ? BREATHE : undefined} skipFocus>
        <view width={size} height={size} borderRadius={size / 2} color={color.accent} pivot={0.5}
          scale={1.15 + level * 0.7} alpha={0.2 + level * 0.3} transition={richMotion() ? FOLLOW : undefined} />
      </view>
    {/if}
    <view width={size} height={size} borderRadius={size / 2} skipFocus
      color={focused ? color.focus : listening ? color.accent : color.lineStrong}
      transition={richMotion() ? { color: motion.fast } : undefined}>
      <Icon name={listening ? "stop-fill" : "microphone"} size={Math.round(size * 0.45)} x={Math.round(size * 0.275)} y={Math.round(size * 0.275)}
        color={focused || listening ? color.lightInk : color.text} />
    </view>
  </View>
{/if}
