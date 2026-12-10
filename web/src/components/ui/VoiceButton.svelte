<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Dictation for a text field (DESIGN.md Voice input): a microphone at the
     field's end that listens for one phrase, writes the words into the field
     as they're recognised, and stops by itself or when pressed again. While
     listening it takes the accent, and a ring around it swells with the
     voice. Where the browser can't recognise speech, nothing is drawn. -->
<script>
  import { onDestroy } from "svelte";
  import Microphone from "phosphor-svelte/lib/Microphone";
  import Stop from "phosphor-svelte/lib/Stop";
  import { dictation, listen, speech, stopListening } from "$lib/speech.svelte.js";
  import { toast } from "$lib/ui.svelte.js";

  /**
   * `value` is the field's text (bindable): what's said is added after what's
   * typed. A field that isn't bound hears it through `ontext(text, final)`
   * instead. `onfinal(text)` hears the finished phrase, to act on it (a
   * search runs, a prompt plays). `label` names the field ("Search").
   */
  let { value = $bindable(""), ontext = null, onfinal = null, label = "", class: className = "" } = $props();

  const me = Symbol("dictation");
  let listening = $derived(dictation.owner === me);
  let before = "";

  function toggle() {
    if (listening) { stopListening(); return; }
    before = (value ?? "").trimEnd();
    listen(me, heard, () => { if (dictation.error) toast(dictation.error, "error"); });
  }

  function heard(text, final) {
    const next = before && text ? `${before} ${text}` : before || text;
    if (ontext) ontext(next, final);
    else value = next;
    if (final && text) onfinal?.(next);
  }

  onDestroy(() => { if (dictation.owner === me) stopListening(); });
</script>

{#if speech.supported}
  <button type="button" class="voice {className}" class:listening onclick={toggle} aria-pressed={listening} aria-label={listening ? "Stop dictation" : label ? `Dictate: ${label}` : "Dictate"} title={listening ? "Stop" : "Speak"} style:--level={listening ? dictation.level : 0}>
    <span class="ring" aria-hidden="true"></span>
    {#if listening}<Stop size={14} weight="fill" />{:else}<Microphone size={17} />{/if}
  </button>
{/if}

<style>
  .voice { position: relative; flex: none; display: grid; place-items: center; width: 32px; height: 32px; border-radius: 50%; color: var(--text-2); transition: background var(--t) var(--ease-out), color var(--t), transform var(--t-release) var(--ease-spring); }
  /* Inside a `.with-voice` field it sits at the field's end. The rule lives here, outranking `.voice` itself, so it
     holds whichever order the stylesheets load in; in app.css it would only tie with `.voice`. */
  :global(.with-voice) > .voice { position: absolute; right: 5px; top: 50%; translate: 0 -50%; }
  .voice:hover { background: var(--surface-3); color: var(--text); }
  .voice:active { transform: scale(var(--press-small)); transition-duration: var(--t), var(--t), var(--t-press); }
  .voice:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .voice > :global(svg) { position: relative; }
  .listening, .listening:hover { color: var(--accent-ink); background: var(--accent); }
  /* The ring swells with the voice (transform and opacity only), and breathes while it's quiet. */
  .ring { position: absolute; inset: 0; border-radius: inherit; background: var(--accent); opacity: 0; transform: scale(1); pointer-events: none; }
  .listening .ring { opacity: calc(0.18 + var(--level) * 0.3); transform: scale(calc(1.15 + var(--level) * 0.75)); transition: transform 90ms linear, opacity 90ms linear; animation: breathe 1.4s var(--ease-in-out) infinite alternate; }
  @keyframes breathe { from { scale: 0.96; } to { scale: 1.08; } }
  @media (prefers-reduced-motion: reduce) {
    .listening .ring { transform: scale(1.25); opacity: 0.3; transition: none; animation: none; }
  }
</style>
