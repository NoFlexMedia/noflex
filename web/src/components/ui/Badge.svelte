<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * A count (DESIGN.md, Chips and badges): the bell's unread, a tab's
   * waiting items. One digit is a circle; 100 and up read "99+". `label`
   * names what's counted for assistive tech ("3 unread"). The accent is for
   * what waits on the viewer; `quiet` is for a total beside a label (a tab's
   * libraries). `class` places it.
   * @type {{ count: number, label?: string, quiet?: boolean, class?: string, [key: string]: any }}
   */
  let { count, label = undefined, quiet = false, class: className = "", ...rest } = $props();
  let shown = $derived(count > 99 ? "99+" : String(count));
</script>

<span {...rest} class="nf-badge {className}" class:quiet>
  {#if label}<span aria-hidden="true">{shown}</span><span class="sr-only">{label}</span>{:else}{shown}{/if}
</span>

<style>
  .nf-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    box-sizing: border-box;
    /* As wide as it is tall at least, so one digit is a circle. */
    min-width: 18px;
    padding: var(--badge-pad);
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-ink);
    font: var(--badge-font);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .quiet { background: var(--surface-3); color: var(--text-2); }
</style>
