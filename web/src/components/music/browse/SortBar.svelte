<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Select from "$components/ui/Select.svelte";

  /** A tab's controls: the sort (kept in the URL as `?sort=`, `fallback` left out) and whatever `children` adds. */
  let { sorts, fallback, children = null } = $props();

  let sort = $derived(page.url.searchParams.get("sort") ?? fallback);
  function choose(value) {
    const next = new URLSearchParams(page.url.searchParams);
    if (value === fallback) next.delete("sort"); else next.set("sort", value);
    goto(`?${next}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
</script>

<div class="bar">
  {@render children?.()}
  <span class="spacer"></span>
  <Select pill value={sort} items={sorts} label="Sort" onchange={choose} />
</div>

<style>
  .bar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-bottom: 22px; }
</style>
