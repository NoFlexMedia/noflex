<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { Tabs } from "bits-ui";
  import Badge from "./Badge.svelte";

  /**
   * `items`: [{ value, label, count?, countLabel?, alert? }]; `countLabel` names what's counted ("2 open"), and `alert` draws a count that waits on the viewer in the accent rather than as a quiet total. Panels go in `children` as <Tabs.Content>.
   * `line` is a page's own sections: a bar across it, the chosen label underlined.
   */
  let { value = $bindable(), items = [], onchange = null, label, line = false, children = null } = $props();
  let list = $state();
  let indicator = $state({ x: 0, w: 0, ready: false });
  // Which edges have tabs scrolled out past them, to fade those edges.
  let edges = $state({ start: false, end: false });
  const measure = () => {
    if (!list) return;
    const max = list.scrollWidth - list.clientWidth;
    edges = { start: list.scrollLeft > 2, end: max - list.scrollLeft > 2 };
  };

  $effect(() => {
    value; items.map((item) => item.label);
    if (!list) return;
    const place = () => {
      const active = list.querySelector('[data-state="active"]');
      if (!active) return;
      const first = !indicator.ready;
      // A line marks the label, not the padding around it.
      const mark = line ? active.querySelector(".label") : null;
      indicator = { x: active.offsetLeft + (mark?.offsetLeft ?? 0), w: mark?.offsetWidth ?? active.offsetWidth, ready: true };
      // On narrow screens the strip scrolls; keep the chosen tab in view.
      if (list.scrollWidth > list.clientWidth) list.scrollTo({ left: active.offsetLeft - (list.clientWidth - active.offsetWidth) / 2, behavior: first ? "instant" : "smooth" });
      measure();
    };
    requestAnimationFrame(place);
    const observer = new ResizeObserver(place);
    observer.observe(list);
    return () => observer.disconnect();
  });
</script>

<Tabs.Root bind:value onValueChange={(next) => onchange?.(next)}>
  <Tabs.List class="tabs" aria-label={label}>
    {#snippet child({ props })}
      <!-- A line's bar is opaque, so it doesn't fade its edges into what's beneath. -->
      <div {...props} bind:this={list} class="{props.class} {line ? 'line' : ''} {edges.start && !line ? 'fade-start' : ''} {edges.end && !line ? 'fade-end' : ''}" onscroll={measure}>
        <span class="indicator" class:ready={indicator.ready} style:width="{indicator.w}px" style:transform="translateX({indicator.x}px)"></span>
        {#each items as item (item.value)}
          <Tabs.Trigger value={item.value}><span class="label">{item.label}</span>{#if item.count != null}<Badge count={item.count} label={item.countLabel} quiet={!item.alert} />{/if}</Tabs.Trigger>
        {/each}
      </div>
    {/snippet}
  </Tabs.List>
  {@render children?.()}
</Tabs.Root>
