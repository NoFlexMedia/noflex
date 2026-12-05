<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import PaperPlaneRight from "phosphor-svelte/lib/PaperPlaneRight";
  import { MAX_COMMENT } from "$lib/photos/social.svelte.js";

  /**
   * A comment box: Enter sends, Shift+Enter starts a new line.
   * `onsend(body)` resolves whether it went; what was typed stays if not.
   */
  let { onsend, busy = false, placeholder = "Add a comment" } = $props();
  let text = $state("");
  let field = $state();
  let left = $derived(MAX_COMMENT - [...text].length);
  let ready = $derived(!!text.trim() && left >= 0 && !busy);

  async function submit(event) {
    event?.preventDefault();
    if (!ready) return;
    if (await onsend(text.trim())) text = "";
    field?.focus();
  }
  function keydown(event) {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      void submit();
    }
  }
</script>

<form class="composer" onsubmit={submit}>
  <textarea bind:this={field} bind:value={text} rows="1" {placeholder} aria-label={placeholder} maxlength={MAX_COMMENT} onkeydown={keydown}></textarea>
  {#if left < 200}<small class:over={left < 0} aria-live="polite">{left}</small>{/if}
  <button class="icon-btn send" class:ready type="submit" aria-label="Send" disabled={!ready}>
    {#if busy}<span class="spinner sm"></span>{:else}<PaperPlaneRight weight="fill" size={18} />{/if}
  </button>
</form>

<style>
  .composer { display: flex; align-items: flex-end; gap: 8px; padding: 8px 8px 8px 14px; border-radius: var(--r-l); background: var(--surface-2); border: 1px solid var(--line); transition: border-color var(--t-fast); }
  .composer:focus-within { border-color: var(--line-strong); }
  textarea { flex: 1; min-width: 0; resize: none; border: 0; outline: none; background: none; color: var(--text); font: inherit; font-size: 0.92rem; line-height: 1.4; padding: 7px 0; max-height: 9.5em; field-sizing: content; }
  textarea::placeholder { color: var(--text-3); }
  small { align-self: center; color: var(--text-3); font-size: 0.74rem; font-variant-numeric: tabular-nums; }
  small.over { color: var(--danger); }
  .send { width: 36px; height: 36px; color: var(--text-3); }
  .send.ready { background: var(--accent); color: var(--accent-ink); }
  .send:disabled { cursor: default; }
  .spinner.sm { width: 16px; height: 16px; }
</style>
