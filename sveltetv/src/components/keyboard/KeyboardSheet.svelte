<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onMount } from "svelte";
  import type { ElementNode } from "svelte-tv-native";
  import { FocusScope, Portal } from "svelte-tv-native/primitives";
  import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import VoiceButton, { VOICE_SIZE } from "$components/keyboard/VoiceButton.svelte";
  import { canDictate } from "$lib/speech.svelte.js";
  import { color, OVERLAY_Z, SCREEN, type, weight } from "$theme";

  /**
   * A line of text typed on the remote, or said: a note for an administrator,
   * a problem described, what Sonic Sage should play. The microphone beside
   * the field takes dictation where the TV recognises speech; `listenFirst`
   * starts listening as the sheet opens, and `acts` makes a finished phrase
   * the answer, as Done would.
   */
  let { title, detail, value: initial = "", placeholder = "", max = 500, listenFirst = false, acts = false, onDone, onDismiss }: {
    title: string; detail?: string; value?: string; placeholder?: string; max?: number; listenFirst?: boolean; acts?: boolean;
    onDone: (value: string) => void; onDismiss: () => void;
  } = $props();
  // svelte-ignore state_referenced_locally
  let value = $state(initial);
  let caret = $state<number>();
  let keyboard = $state.raw<Keyboard>();
  let voice = $state.raw<VoiceButton>();
  let mic: ElementNode | undefined;
  let hearing = $state(false);
  const VOICE = canDictate();
  const LEFT = (SCREEN.width - KEYBOARD_WIDTH) / 2;
  const FIELD_Y = 250;
  const FIELD = KEYBOARD_WIDTH - (VOICE ? VOICE_SIZE + 16 : 0);
  // svelte-ignore state_referenced_locally
  onMount(() => { if (listenFirst && VOICE) queueMicrotask(() => { mic?.setFocus(); voice?.toggle(); }); });
</script>

<Portal>
  <FocusScope width={SCREEN.width} height={SCREEN.height} zIndex={OVERLAY_Z + 10} {onDismiss}
    onCaptureKey={(event) => keyboard?.captureKey(event)}
    onLeft={() => true} onRight={() => true} onUp={() => true} onDown={() => true}>
    <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
    <text x={LEFT} y={96} width={KEYBOARD_WIDTH} contain="width" maxLines={1} fontSize={type.title} fontWeight={weight.semibold} skipFocus>{title}</text>
    {#if detail}
      <text x={LEFT} y={156} width={KEYBOARD_WIDTH} contain="width" maxLines={2} lineHeight={34} fontSize={type.caption} color={color.text2} skipFocus>{detail}</text>
    {/if}
    <TextField x={LEFT} y={FIELD_Y} width={FIELD} height={88} fontSize={type.body} {value} {caret}
      placeholder={hearing ? "Listening…" : placeholder} active />
    {#if VOICE}
      <view x={LEFT + FIELD + 16} y={FIELD_Y + 6} width={VOICE_SIZE} height={VOICE_SIZE} forwardFocus={0}
        onDown={() => { keyboard?.focus(); return true; }}>
        <VoiceButton bind:this={voice} id="sheet-voice" ref={(node) => { mic = node; }} {value} prompt={title} active
          onListening={(on) => { hearing = on; }}
          onText={(next) => { value = next.slice(0, max); }}
          onFinal={(next) => { if (acts && next.trim()) onDone(next.trim().slice(0, max)); }} />
      </view>
    {/if}
    <view x={LEFT} y={FIELD_Y + 120} width={KEYBOARD_WIDTH} height={KEYBOARD_HEIGHT} forwardFocus={0}
      onUp={() => { if (!mic) return false; mic.setFocus(); return true; }}>
      <Keyboard bind:this={keyboard} id="sheet-keys" autofocus {value}
        onChange={(next) => { value = next.slice(0, max); }} onCaret={(index) => { caret = index; }}
        submitLabel="Done" onSubmit={() => onDone(value.trim())} />
    </view>
    <text x={LEFT} y={FIELD_Y + 140 + KEYBOARD_HEIGHT} width={KEYBOARD_WIDTH} contain="width" maxLines={1} fontSize={22} color={color.text3} skipFocus>
      {hearing ? "Say it now · Back drops it" : "Done keeps it · Back leaves it as it was"}
    </text>
  </FocusScope>
</Portal>
