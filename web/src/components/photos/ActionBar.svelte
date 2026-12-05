<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import X from "phosphor-svelte/lib/X";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";

  /**
   * What can be done to the photos picked, over the top of the page.
   * `actions`: [{ key, label, icon, run, danger? }]; `onclear()` unpicks.
   */
  let { count, actions, onclear, busy = false } = $props();
</script>

<div class="bar" role="toolbar" aria-label="Selected photos" transition:fly={{ y: -16, duration: 220, easing: cubicOut }}>
  <button class="icon-btn" type="button" aria-label="Clear the selection" onclick={onclear}><X /></button>
  <strong aria-live="polite">{count} selected</strong>
  <span class="spacer"></span>
  {#if busy}<span class="spinner sm" aria-label="Working"></span>{/if}
  {#each actions as action (action.key)}
    <button class="icon-btn" class:danger={action.danger} type="button" title={action.label} aria-label={action.label} disabled={busy} onclick={action.run}><action.icon /></button>
  {/each}
</div>

<style>
  .bar { position: fixed; z-index: 60; top: 0; left: var(--nav-w); right: 0; height: var(--topbar-h); display: flex; align-items: center; gap: 6px; padding: 0 var(--gutter); background: rgb(14 16 21 / 0.94); backdrop-filter: blur(18px) saturate(1.3); border-bottom: 1px solid var(--line); }
  strong { font-weight: 650; font-variant-numeric: tabular-nums; }
  .spacer { flex: 1; }
  .icon-btn.danger:hover { color: var(--danger); }
  @media (max-width: 759px) { .bar { left: 0; padding: 0 8px; gap: 2px; } }
</style>
