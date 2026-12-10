<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import SourceCredit from "./SourceCredit.svelte";

  /**
   * An artist's biography or an album's description: three lines, and "More"
   * when there's more than that, which opens the rest in place. `source` is
   * where it's quoted from (`Work.overviewSource`), credited under it.
   * @type {{ text: string, label: string, source?: any }}
   */
  let { text, label, source = null } = $props();

  let open = $state(false);
  let body = $state();
  let overflows = $state(false);
  // Measured while clamped: a short text never offers "More".
  $effect(() => {
    void text;
    if (!body || open) return;
    const measure = () => { overflows = body.scrollHeight > body.clientHeight + 1; };
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(body);
    return () => watch.disconnect();
  });
</script>

<section class="about" aria-label={label}>
  <p class="text" class:clamp-3={!open} bind:this={body}>{text}</p>
  {#if overflows || open}
    <button class="more" aria-expanded={open} onclick={() => (open = !open)}>{open ? "Less" : "More"}</button>
  {/if}
  <SourceCredit {source} />
</section>

<style>
  .about { display: grid; justify-items: start; gap: 4px; max-width: 720px; }
  .text { color: var(--text-2); font-size: 0.98rem; line-height: 1.6; white-space: pre-line; }
  .more { color: var(--text); font-size: 0.88rem; font-weight: 650; border-radius: 6px; padding: 2px 0; }
  .more:hover { text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
</style>
