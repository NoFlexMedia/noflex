<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import X from "phosphor-svelte/lib/X";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import Tip from "$components/ui/Tip.svelte";

  /**
   * What can be done to the photos picked, over the top of the page.
   * `actions`: [{ key, label, icon, run, danger?, disabled? }]; `onclear()` unpicks.
   * `label` says what's picked, "{count} selected" unless given.
   */
  let { count, actions, onclear, busy = false, label = null } = $props();
</script>

<div class="bar" role="toolbar" aria-label="Selected photos" transition:fly={{ y: -16, duration: 220, easing: cubicOut }}>
  <Tip text="Clear the selection" side="bottom" hint="Esc">
    {#snippet children(props)}<button {...props} class="icon-btn" type="button" aria-label="Clear the selection" onclick={onclear}><X /></button>{/snippet}
  </Tip>
  <strong aria-live="polite">{label ?? `${count} selected`}</strong>
  <span class="spacer"></span>
  {#if busy}<span class="spinner sm" aria-label="Working"></span>{/if}
  {#each actions as action (action.key)}
    <Tip text={action.label} side="bottom">
      {#snippet children(props)}<button {...props} class="icon-btn" class:danger={action.danger} type="button" aria-label={action.label} disabled={busy || action.disabled} onclick={action.run}><action.icon /></button>{/snippet}
    </Tip>
  {/each}
</div>

<style>
  /* Over the top bar, on the surface it takes when the page scrolls under it. */
  .bar { position: fixed; z-index: 60; top: 0; left: var(--nav-w); right: 0; height: var(--topbar-h); display: flex; align-items: center; gap: 6px; padding: 0 var(--gutter) 0 max(var(--gutter), 44px); background: rgb(7 8 11 / 0.9); backdrop-filter: blur(22px) saturate(1.5); border-bottom: 1px solid var(--line); }
  strong { font-weight: 650; font-variant-numeric: tabular-nums; }
  .spacer { flex: 1; }
  .bar :global(.icon-btn.danger:hover) { color: var(--danger); }
  @media (max-width: 759px) { .bar { left: 0; padding: 0 8px; gap: 2px; } }
</style>
