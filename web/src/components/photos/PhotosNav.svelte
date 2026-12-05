<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { page } from "$app/state";

  /** Photos' own places, as tabs that are links; on a phone the strip scrolls. */
  const PLACES = [
    { href: "/photos", label: "Timeline" },
    { href: "/photos/albums", label: "Albums" },
    { href: "/photos/sharing", label: "Sharing" },
    { href: "/photos/favorites", label: "Favorites" },
    { href: "/photos/archive", label: "Archive" },
    { href: "/photos/trash", label: "Trash" },
  ];

  const here = (href) => {
    const path = page.url.pathname;
    if (href === "/photos") return path === "/photos";
    if (href === "/photos/sharing") return path.startsWith(href) || path.startsWith("/photos/partners/");
    return path.startsWith(href);
  };

  let list = $state();
  let indicator = $state({ x: 0, w: 0, ready: false });
  let edges = $state({ start: false, end: false });
  const measure = () => {
    if (!list) return;
    const max = list.scrollWidth - list.clientWidth;
    edges = { start: list.scrollLeft > 2, end: max - list.scrollLeft > 2 };
  };
  $effect(() => {
    page.url.pathname;
    if (!list) return;
    const place = () => {
      const active = list.querySelector('[aria-current="page"]');
      if (!active) { indicator = { ...indicator, ready: false }; return; }
      const first = !indicator.ready;
      indicator = { x: active.offsetLeft, w: active.offsetWidth, ready: true };
      if (list.scrollWidth > list.clientWidth) list.scrollTo({ left: active.offsetLeft - (list.clientWidth - active.offsetWidth) / 2, behavior: first ? "instant" : "smooth" });
      measure();
    };
    requestAnimationFrame(place);
    const observer = new ResizeObserver(place);
    observer.observe(list);
    return () => observer.disconnect();
  });
</script>

<nav class="places" aria-label="Photos">
  <div class="tabs" class:fade-start={edges.start} class:fade-end={edges.end} bind:this={list} onscroll={measure}>
    <span class="indicator" class:ready={indicator.ready} style:width="{indicator.w}px" style:transform="translateX({indicator.x}px)"></span>
    {#each PLACES as place (place.href)}
      <a href={place.href} aria-current={here(place.href) ? "page" : undefined} data-sveltekit-preload-data="hover">{place.label}</a>
    {/each}
  </div>
</nav>

<style>
  .places { padding: calc(var(--topbar-h) + 12px) var(--gutter) 0; max-width: 1680px; margin: 0 auto; }
  .places ~ :global(.page) { padding-top: 22px; }
  @media (max-width: 759px) { .tabs { width: 100%; } }
</style>
