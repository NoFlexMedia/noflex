<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { askedText, closeText } from "$lib/textPrompt.svelte.js";
  import KeyboardSheet from "$components/keyboard/KeyboardSheet.svelte";

  const ask = $derived(askedText());
</script>

{#each ask ? [ask] : [] as open (open)}
  <KeyboardSheet title={open.title} detail={open.detail} placeholder={open.placeholder} value={open.value ?? ""} max={open.max ?? 120}
    onDone={(text) => { if (askedText() !== open) return; closeText(); if (text.trim()) open.done(text.trim()); }}
    onDismiss={() => { if (askedText() === open) closeText(); }} />
{/each}
