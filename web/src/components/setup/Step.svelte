<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * One step's page: what it's about, then its controls rolling in beneath.
   * `wide` lets the body run past reading width, for grids of cards.
   */
  let { eyebrow = null, title, lead = null, wide = false, children } = $props();
</script>

<article class="step" class:wide>
  <header>
    {#if eyebrow}<p class="eyebrow">{eyebrow}</p>{/if}
    <h1>{title}</h1>
    {#if lead}<p class="lead">{lead}</p>{/if}
  </header>
  <div class="body">{@render children()}</div>
</article>

<style>
  .step { display: grid; gap: 28px; max-width: 760px; }
  .step.wide { max-width: 980px; }
  header { display: grid; gap: 12px; }
  h1 { font-size: clamp(1.9rem, 3.4vw, 2.9rem); font-weight: 700; letter-spacing: -0.04em; line-height: 1.05; }
  .lead { max-width: 620px; color: var(--text-2); font-size: 1.02rem; line-height: 1.6; }
  .body { display: grid; gap: 18px; min-width: 0; }
  /* What a step holds rises in after its heading, one piece at a time. */
  .body > :global(*) { animation: fade-up var(--t-slow) var(--ease-out) both; }
  .body > :global(:nth-child(1)) { animation-delay: 90ms; }
  .body > :global(:nth-child(2)) { animation-delay: 150ms; }
  .body > :global(:nth-child(3)) { animation-delay: 210ms; }
  .body > :global(:nth-child(4)) { animation-delay: 270ms; }
  .body > :global(:nth-child(n + 5)) { animation-delay: 330ms; }
  @media (prefers-reduced-motion: reduce) { .body > :global(*) { animation: none; } }
</style>
