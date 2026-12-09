<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Path from "phosphor-svelte/lib/Path";
  import IntersectThree from "phosphor-svelte/lib/IntersectThree";
  import { playMusic } from "$lib/music/player.svelte.js";
  import { mix, openMix } from "$lib/music/mix.svelte.js";
  import Badge from "$components/ui/Badge.svelte";
  import SonicAdventure from "./SonicAdventure.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /**
   * Sonic Sage: a line describing what to hear, played as a queue of what
   * sounds like it. Beside it, Sonic Adventure's way in.
   */
  let text = $state("");
  let adventure = $state(false);
  let busy = $state(false);

  async function submit(event) {
    event?.preventDefault();
    const wanted = text.trim();
    if (!wanted || busy) return;
    busy = true;
    try { await playMusic({ sage: wanted }); } finally { busy = false; }
  }
</script>

<div class="sonic">
  <form class="sage" onsubmit={submit}>
    <label class="field">
      <span class="sr-only">Describe what you want to hear</span>
      <span class="with-voice"><input type="text" bind:value={text} placeholder="Describe what you want to hear…" autocomplete="off" enterkeyhint="go" maxlength="200" /><VoiceButton bind:value={text} label="Describe what you want to hear" onfinal={(said) => { text = said; submit(); }} /></span>
    </label>
    <button class="btn primary" type="submit" disabled={!text.trim() || busy}>{#if busy}<span class="spinner sm"></span>{:else}<ArrowRight size={17} weight="bold" />{/if}Play</button>
  </form>
  <button class="btn outline" onclick={() => (adventure = true)}><Path size={17} />Sonic Adventure</button>
  <button class="btn outline" onclick={openMix}><IntersectThree size={17} />Mix builder{#if mix.seeds.length}<Badge count={mix.seeds.length} label="{mix.seeds.length} in your mix" />{/if}</button>
</div>

<SonicAdventure bind:open={adventure} />

<style>
  .sonic { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }
  .sage { flex: 1 1 420px; display: flex; gap: 8px; min-width: 0; }
  .field { flex: 1; min-width: 0; }
  input { width: 100%; height: 42px; padding: 0 16px; border-radius: var(--r); background: var(--surface-2); border: 1px solid var(--line); color: var(--text); font-size: 0.96rem; transition: border-color var(--t), background var(--t); }
  input:focus { outline: none; border-color: var(--line-strong); background: var(--surface-3); }
  input::placeholder { color: var(--text-3); }
</style>
