<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";

  /**
   * Photos' own places, as tabs that are links, and its search box. On a
   * phone the strip scrolls under the box.
   */
  const PLACES = [
    { href: "/photos", label: "Timeline" },
    { href: "/photos/people", label: "People & pets" },
    { href: "/photos/places", label: "Places" },
    { href: "/photos/albums", label: "Albums" },
    { href: "/photos/sharing", label: "Sharing" },
    { href: "/photos/favorites", label: "Favorites" },
    { href: "/photos/archive", label: "Archive" },
    { href: "/photos/trash", label: "Trash" },
    { href: "/photos/duplicates", label: "Duplicates" },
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

  // The box shows the search on screen, and keeps what's typed otherwise.
  let text = $state("");
  $effect(() => {
    if (page.url.pathname === "/photos/search") text = page.url.searchParams.get("q") ?? "";
  });
  function search(event) {
    event.preventDefault();
    const q = text.trim();
    if (q) goto(`/photos/search?q=${encodeURIComponent(q)}`, { keepFocus: true });
  }
</script>

<nav class="places" aria-label="Photos">
  <div class="tabs" class:fade-start={edges.start} class:fade-end={edges.end} bind:this={list} onscroll={measure}>
    <span class="indicator" class:ready={indicator.ready} style:width="{indicator.w}px" style:transform="translateX({indicator.x}px)"></span>
    {#each PLACES as place (place.href)}
      <a href={place.href} aria-current={here(place.href) ? "page" : undefined} data-sveltekit-preload-data="hover">{place.label}</a>
    {/each}
  </div>
  <form class="search" role="search" onsubmit={search}>
    <MagnifyingGlass size={18} />
    <input type="search" bind:value={text} placeholder="Search your photos" aria-label="Search your photos" maxlength="200" />
  </form>
</nav>

<style>
  .places { display: flex; align-items: center; gap: 12px; padding: calc(var(--topbar-h) + 12px) var(--gutter) 0; max-width: 1680px; margin: 0 auto; }
  .places ~ :global(.page) { padding-top: 22px; }
  .tabs { flex: 0 1 auto; min-width: 0; }
  .search { display: flex; align-items: center; gap: 8px; flex: 1 0 200px; max-width: 360px; margin-left: auto; height: 42px; padding: 0 14px; border-radius: 999px; background: var(--surface); border: 1px solid var(--line); color: var(--text-3); transition: border-color var(--t) var(--ease-out), box-shadow var(--t) var(--ease-out); }
  .search:focus-within { border-color: rgb(165 220 255 / 0.6); box-shadow: 0 0 0 4px rgb(165 220 255 / 0.12); color: var(--text-2); }
  .search input { flex: 1; min-width: 0; height: 100%; border: 0; background: none; color: var(--text); font: inherit; outline: none; }
  @media (max-width: 1100px) {
    .places { flex-wrap: wrap; }
    .search { order: -1; flex-basis: 100%; max-width: none; margin-left: 0; }
    .tabs { width: 100%; }
  }
</style>
