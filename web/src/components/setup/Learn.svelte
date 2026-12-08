<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import Lightbulb from "phosphor-svelte/lib/Lightbulb";

  /**
   * A step's "how this works": closed by default, so the lesson is there for
   * whoever wants it and never stands between anyone and the choice.
   * `children` is the explanation; `figure`, a diagram drawn above it.
   * `icon` and `controls` make it a "more options" fold instead: settings
   * most people leave alone, laid out full width.
   */
  let { title, open = $bindable(false), figure = null, icon = Lightbulb, controls = false, children } = $props();
  const id = `learn-${Math.random().toString(36).slice(2, 8)}`;
</script>

<section class="learn" class:open class:controls>
  <button type="button" class="head" aria-expanded={open} aria-controls={id} onclick={() => (open = !open)}>
    <span class="bulb">{#if icon}{@const Glyph = icon}<Glyph size={16} weight={open ? "fill" : "regular"} />{/if}</span>
    <span class="title">{title}</span>
    <span class="caret"><CaretDown size={14} /></span>
  </button>
  <div class="body" {id} inert={!open}>
    <div class="inner">
      {#if figure}<div class="figure">{@render figure()}</div>{/if}
      <div class="text">{@render children()}</div>
    </div>
  </div>
</section>

<style>
  .learn { border-radius: var(--r); border: 1px solid var(--line); background: var(--surface); transition: border-color var(--t) var(--ease-out), background var(--t) var(--ease-out); }
  .learn.open { border-color: var(--line-strong); background: rgb(255 255 255 / 0.045); }
  .head { display: flex; align-items: center; gap: 10px; width: 100%; padding: 11px 14px; border-radius: inherit; color: var(--text-2); font-size: 0.88rem; font-weight: 600; text-align: left; transition: color var(--t-fast); }
  .head:hover, .head:focus-visible { color: var(--text); }
  .head:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .bulb { display: grid; place-items: center; width: 26px; height: 26px; border-radius: 8px; background: var(--surface-2); color: var(--text-2); transition: background var(--t), color var(--t); }
  .open .bulb { background: var(--accent-soft); color: var(--accent); }
  .title { flex: 1; }
  .caret { display: grid; transition: transform var(--t) var(--ease-out); }
  .open .caret { transform: rotate(180deg); }
  /* Grid rows animate to the content's own height, so nothing is measured. */
  .body { display: grid; grid-template-rows: 0fr; transition: grid-template-rows var(--t-slow) var(--ease-out); }
  .open .body { grid-template-rows: 1fr; }
  .inner { overflow: hidden; min-height: 0; }
  .figure { margin: 4px 14px 0; opacity: 0; transform: translateY(6px); transition: opacity var(--t) var(--ease-out), transform var(--t-slow) var(--ease-out); }
  .text { display: grid; gap: 8px; padding: 10px 16px 16px 50px; color: var(--text-2); font-size: 0.88rem; line-height: 1.6; opacity: 0; transition: opacity var(--t) var(--ease-out); }
  .open .figure, .open .text { opacity: 1; transform: none; transition-delay: 80ms; }
  .text :global(strong) { color: var(--text); font-weight: 600; }
  .text :global(p) { margin: 0; }
  .controls .text { gap: 16px; padding-left: 16px; color: var(--text); line-height: 1.45; }
  @media (max-width: 560px) { .text { padding-left: 16px; } }
</style>
