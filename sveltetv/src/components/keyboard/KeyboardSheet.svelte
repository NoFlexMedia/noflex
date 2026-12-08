<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { FocusScope, Portal } from "svelte-tv-native/primitives";
  import Keyboard, { KEYBOARD_HEIGHT, KEYBOARD_WIDTH } from "$components/keyboard/Keyboard.svelte";
  import TextField from "$components/keyboard/TextField.svelte";
  import { color, OVERLAY_Z, SCREEN, type, weight } from "$theme";

  /** A line of text typed on the remote: a note for an administrator, a problem described. */
  let { title, detail, value: initial = "", placeholder = "", max = 500, onDone, onDismiss }: {
    title: string; detail?: string; value?: string; placeholder?: string; max?: number;
    onDone: (value: string) => void; onDismiss: () => void;
  } = $props();
  // svelte-ignore state_referenced_locally
  let value = $state(initial);
  let caret = $state<number>();
  let keyboard = $state.raw<Keyboard>();
  const LEFT = (SCREEN.width - KEYBOARD_WIDTH) / 2;
  const FIELD_Y = 250;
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
    <TextField x={LEFT} y={FIELD_Y} width={KEYBOARD_WIDTH} height={88} fontSize={type.body} {value} {caret} {placeholder} active />
    <Keyboard bind:this={keyboard} id="sheet-keys" autofocus x={LEFT} y={FIELD_Y + 120} {value}
      onChange={(next) => { value = next.slice(0, max); }} onCaret={(index) => { caret = index; }}
      submitLabel="Done" onSubmit={() => onDone(value.trim())} />
    <text x={LEFT} y={FIELD_Y + 140 + KEYBOARD_HEIGHT} width={KEYBOARD_WIDTH} contain="width" maxLines={1} fontSize={22} color={color.text3} skipFocus>Done keeps it · Back leaves it as it was</text>
  </FocusScope>
</Portal>
