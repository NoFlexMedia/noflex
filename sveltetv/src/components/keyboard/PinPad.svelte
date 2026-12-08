<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  export const PIN_MIN = 4;
  const PIN_MAX = 6;
  const KEY = { width: 132, height: 96 };
  const GAP = 12;
  export const PIN_PAD_WIDTH = KEY.width * 3 + GAP * 2;
  export const PIN_PAD_HEIGHT = KEY.height * 4 + GAP * 3;
</script>

<script lang="ts">
  import { Column, type ColumnProps } from "svelte-tv-native";
  import EntryKey from "./EntryKey.svelte";
  import KeyRow from "./KeyRow.svelte";
  import { textKeys } from "./input.js";

  let { value, onChange, onSubmit, ...props }: ColumnProps & {
    value: string;
    onChange: (value: string) => void;
    onSubmit: () => void;
  } = $props();
  const ready = $derived(value.length >= PIN_MIN);
  const insert = (digit: string) => { if (value.length < PIN_MAX) onChange(value + digit); };
  const erase = () => onChange(value.slice(0, -1));
  function submit() {
    if (ready) onSubmit();
  }
  const captureKey = textKeys({
    accepts: (key) => key >= "0" && key <= "9",
    insert,
    erase: () => { if (!value) return false; erase(); return true; },
    submit,
  });
</script>

<Column {...props} onCaptureKey={captureKey} width={PIN_PAD_WIDTH} height={PIN_PAD_HEIGHT} gap={GAP} scroll="none">
  {#each ["123", "456", "789"] as row}
    <KeyRow width={PIN_PAD_WIDTH} height={KEY.height} gap={GAP}>
      {#each Array.from(row) as digit}
        <EntryKey id={`pin-${digit}`} label={digit} {...KEY} pad onPress={() => insert(digit)} />
      {/each}
    </KeyRow>
  {/each}
  <KeyRow width={PIN_PAD_WIDTH} height={KEY.height} gap={GAP}>
    <EntryKey id="pin-erase" label="Delete digit" icon="backspace" {...KEY} pad onPress={erase} />
    <EntryKey id="pin-0" label="0" {...KEY} pad onPress={() => insert("0")} />
    <EntryKey id="pin-submit" label="Unlock" icon="check" {...KEY} pad tone={ready ? "primary" : "normal"} onPress={submit} />
  </KeyRow>
</Column>
