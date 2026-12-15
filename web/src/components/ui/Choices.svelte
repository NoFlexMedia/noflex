<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";

  /**
   * One choice among a few, each a card that says what it means. `items`:
   * [{ value, title, body, icon?, note?, disabled? }]; `note` is a short tag
   * beside the title ("Recommended"). Radios underneath, so arrows move
   * between them and a screen reader hears a group.
   */
  let { value = $bindable(), items = [], label, name = `choice-${Math.random().toString(36).slice(2, 8)}`, columns = 0, disabled = false, onchange = null } = $props();

  function pick(next) {
    if (next === value) return;
    value = next;
    onchange?.(next);
  }
</script>

<div class="choices stagger" role="radiogroup" aria-label={label} style:--cols={columns || items.length}>
  {#each items as item, index (item.value)}
    {@const Glyph = item.icon}
    <label class="choice" class:on={value === item.value} class:off={disabled || item.disabled} style:--i={index}>
      <input type="radio" {name} value={item.value} checked={value === item.value} disabled={disabled || item.disabled} onchange={() => pick(item.value)} />
      <span class="face">
        <span class="top">
          {#if Glyph}<span class="glyph"><Glyph size={20} /></span>{/if}
          <span class="tick" aria-hidden="true"><Check size={12} weight="bold" /></span>
        </span>
        <strong>{item.title}{#if item.note}<span class="note">{item.note}</span>{/if}</strong>
        <small>{item.body}</small>
      </span>
    </label>
  {/each}
</div>

<style>
  .choices { display: grid; grid-template-columns: repeat(var(--cols), minmax(0, 1fr)); gap: 10px; }
  /* The label is what's hit and never moves, so a release near its edge still lands; its face lifts and sinks. */
  .choice { position: relative; display: grid; cursor: pointer; }
  .face { display: grid; align-content: start; gap: 6px; padding: 16px; border-radius: var(--r); border: 1px solid var(--line); background: var(--surface); transition: border-color var(--t) var(--ease-out), background var(--t) var(--ease-out), transform var(--t-release) var(--ease-spring), box-shadow var(--t) var(--ease-out); }
  .choice:hover .face { border-color: var(--line-strong); background: var(--surface-2); transform: translateY(-2px); }
  .choice:active .face { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .choice.on .face { border-color: var(--accent); background: rgb(212 255 90 / 0.05); box-shadow: 0 0 0 1px var(--accent) inset; }
  .choice.off { opacity: 0.5; cursor: not-allowed; }
  .choice.off .face { transform: none; }
  .choice:has(input:focus-visible) .face { outline: 2px solid var(--focus); outline-offset: 3px; }
  input { position: absolute; opacity: 0; pointer-events: none; }
  .top { display: flex; align-items: flex-start; justify-content: space-between; min-height: 22px; margin-bottom: 4px; }
  .glyph { display: grid; place-items: center; width: 38px; height: 38px; border-radius: 11px; background: var(--surface-2); color: var(--text-2); transition: background var(--t), color var(--t); }
  .on .glyph { background: var(--accent-soft); color: var(--accent); }
  .tick { display: grid; place-items: center; width: 22px; height: 22px; margin-left: auto; border-radius: 50%; border: 1.5px solid var(--line-strong); color: var(--accent-ink); transition: background var(--t-fast), border-color var(--t-fast); }
  .tick :global(svg) { transform: scale(0); transition: transform var(--t) var(--ease-spring); }
  .on .tick { background: var(--accent); border-color: var(--accent); }
  .on .tick :global(svg) { transform: scale(1); }
  strong { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 8px; font-size: 0.95rem; font-weight: 650; }
  .note { font-size: 0.7rem; font-weight: 650; letter-spacing: 0.04em; color: var(--accent); }
  small { color: var(--text-3); font-size: 0.82rem; line-height: 1.5; }
  @media (max-width: 720px) { .choices { grid-template-columns: 1fr; } }
</style>
