<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import ChoiceTile from "./ChoiceTile.svelte";

  /**
   * A rail of ways into Discover: genres as cards with a title's backdrop,
   * studios and networks as logo tiles, streaming services as their icons.
   * `items`: `{ id, name, imageUrl, tone }`; `hrefOf(item)` is where each opens.
   * `loading` holds the rail's shape with skeletons.
   */
  let { title, eyebrow = null, items = [], variant = "logo", hrefOf, loading = false, id = title.toLowerCase().replace(/\W+/g, "-") } = $props();

  let track = $state();
  let atStart = $state(true);
  let atEnd = $state(false);

  function measure() {
    if (!track) return;
    atStart = track.scrollLeft < 8;
    atEnd = track.scrollLeft + track.clientWidth >= track.scrollWidth - 8;
  }
  const page = (direction) => track?.scrollBy({ left: direction * track.clientWidth * 0.85, behavior: "smooth" });
  $effect(() => {
    if (!track) return;
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(track);
    return () => observer.disconnect();
  });
</script>

<section class="rail {variant}" aria-labelledby="rail-{id}" aria-busy={loading}>
  <header>
    <div>
      {#if eyebrow}<span class="eyebrow">{eyebrow}</span>{/if}
      <h2 id="rail-{id}">{title}</h2>
    </div>
    <div class="nav">
      <button class="icon-btn sm solid" aria-label="Scroll {title} back" disabled={atStart} onclick={() => page(-1)}><CaretLeft size={18} /></button>
      <button class="icon-btn sm solid" aria-label="Scroll {title} forward" disabled={atEnd} onclick={() => page(1)}><CaretRight size={18} /></button>
    </div>
  </header>
  <div class="viewport" class:fade-start={!atStart} class:fade-end={!atEnd}>
    <div class="track" class:stagger={!loading} bind:this={track} onscroll={measure}>
      {#if loading}
        {#each Array(variant === "icon" ? 10 : 7) as _}<div class="slot"><div class="skeleton shape"></div></div>{/each}
      {:else}
        {#each items as item, index (item.id)}
          <div class="slot" style:--i={index}><ChoiceTile {item} {variant} href={hrefOf(item)} /></div>
        {/each}
      {/if}
    </div>
  </div>
</section>

<style>
  .rail { margin-top: 38px; min-width: 0; }
  header { display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; margin-bottom: 14px; }
  h2 { font-size: 1.16rem; }
  .nav { display: flex; gap: 6px; opacity: 0; transition: opacity var(--t) var(--ease-out); }
  .rail:hover .nav, .nav:focus-within { opacity: 1; }
  .nav button:disabled { opacity: 0.3; }
  .viewport { position: relative; margin: 0 calc(var(--gutter) * -1); }
  .viewport::before, .viewport::after { content: ""; position: absolute; top: 0; bottom: 0; width: var(--gutter); z-index: 2; pointer-events: none; opacity: 0; transition: opacity var(--t); }
  .viewport::before { left: 0; background: linear-gradient(to right, var(--bg), transparent); }
  .viewport::after { right: 0; background: linear-gradient(to left, var(--bg), transparent); }
  .viewport.fade-start::before, .viewport.fade-end::after { opacity: 1; }
  .track { display: grid; grid-auto-flow: column; gap: clamp(12px, 1.3vw, 18px); overflow-x: auto; overflow-anchor: none; overscroll-behavior-x: contain; scroll-snap-type: x mandatory; scroll-padding-inline: var(--gutter); margin-top: -4px; padding: 12px var(--gutter) 14px; scrollbar-width: none; }
  .track::-webkit-scrollbar { display: none; }
  .genre .track { grid-auto-columns: clamp(220px, 24vw, 300px); }
  .logo .track { grid-auto-columns: clamp(156px, 16vw, 210px); }
  .icon .track { grid-auto-columns: clamp(88px, 8vw, 104px); }
  .slot { scroll-snap-align: start; min-width: 0; }
  .shape { border-radius: var(--r); }
  .genre .shape { aspect-ratio: 16 / 9; }
  .logo .shape { aspect-ratio: 16 / 9; }
  .icon .shape { aspect-ratio: 1; border-radius: 22%; }
  @media (hover: none) { .nav { display: none; } }
</style>
