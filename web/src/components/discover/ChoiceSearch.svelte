<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import Plus from "phosphor-svelte/lib/Plus";
  import { choiceOf, choices, logoTile } from "$lib/discoverFilter.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import Chip from "$components/ui/Chip.svelte";

  /**
   * Picks studios, networks or keywords by name: what's picked as chips,
   * then what the provider suggests (`featured`) or what matches the text.
   */
  let { kind, facet, selected = [], onchange, label, placeholder, featured = false } = $props();

  let text = $state("");
  let found = $state.raw([]);
  let suggested = $state.raw([]);
  let searching = $state(false);
  let failed = $state("");
  let timer;

  $effect(() => {
    if (!featured) return;
    const asked = kind;
    choices(asked, facet).then((list) => { if (asked === kind) suggested = list; }, () => {});
  });

  function search(value) {
    text = value;
    clearTimeout(timer);
    if (!value.trim()) { found = []; searching = false; failed = ""; return; }
    searching = true;
    // Waits for a pause in typing: every search is a request to the provider.
    timer = setTimeout(async () => {
      const asked = value;
      try {
        const list = await choices(kind, facet, { query: asked });
        if (asked === text) { found = list; failed = ""; }
      } catch (cause) {
        if (asked === text) failed = cause.message;
      } finally {
        if (asked === text) searching = false;
      }
    }, 280);
  }

  const toggle = (id) => onchange(selected.includes(id) ? selected.filter((other) => other !== id) : [...selected, id]);
  let offered = $derived((text.trim() ? found : suggested).filter((choice) => !selected.includes(choice.id)).slice(0, 8));
</script>

<div class="picker">
  {#if selected.length}
    <div class="picked">
      {#each selected as id (id)}
        {@const choice = choiceOf(kind, facet, id)}
        <Chip label={choice?.name ?? "…"} size="regular" selected onremove={() => toggle(id)} />
      {/each}
    </div>
  {/if}
  <label class="search">
    <MagnifyingGlass size={16} />
    <input class="bare" value={text} oninput={(event) => search(event.currentTarget.value)} {placeholder} aria-label={label} />
    {#if searching}<span class="spinner sm"></span>{/if}
  </label>
  {#if failed}
    <p class="note">Couldn’t search: {failed}</p>
  {:else if text.trim() && !searching && !found.length}
    <p class="note">Nothing called “{text.trim()}”.</p>
  {/if}
  {#if offered.length}
    <ul class="offers">
      {#each offered as choice (choice.id)}
        <li>
          <button class="offer" onclick={() => toggle(choice.id)}>
            {#if facet !== "KEYWORD"}
              <span class="logo" data-tile={choice.imageUrl ? logoTile(choice.tone) : null}>{#if choice.imageUrl}<img src={mediaUrl(choice.imageUrl)} alt="" loading="lazy" />{/if}</span>
            {/if}
            <span class="offer-name">{choice.name}</span>
            <Plus size={14} />
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .picker { display: grid; gap: 8px; }
  .picked { display: flex; flex-wrap: wrap; gap: 6px; }
  .search { display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 12px; border: 1px solid var(--line); border-radius: var(--r-s, 10px); background: rgb(255 255 255 / 0.03); color: var(--text-3); transition: border-color var(--t), box-shadow var(--t); }
  .search:focus-within { border-color: rgb(165 220 255 / 0.6); box-shadow: 0 0 0 4px rgb(165 220 255 / 0.12); }
  .bare { flex: 1; min-width: 0; height: 100%; background: none; border: 0; outline: none; color: var(--text); font: inherit; font-size: 0.9rem; }
  .note { font-size: 0.8rem; color: var(--text-3); padding: 0 2px; }
  .offers { display: grid; gap: 1px; list-style: none; margin: 0; padding: 0; }
  .offer { display: flex; align-items: center; gap: 10px; width: 100%; padding: 6px 8px; border-radius: 9px; color: var(--text-2); font-size: 0.88rem; text-align: left; transition: background var(--t-fast), color var(--t-fast); }
  .offer:hover { background: var(--surface-2); color: var(--text); }
  .offer:active { transform: scale(0.98); }
  .offer :global(svg) { color: var(--text-3); flex: none; }
  .logo { display: grid; place-items: center; flex: none; width: 52px; height: 28px; padding: 3px 6px; border-radius: 6px; background: var(--surface-2); }
  .logo[data-tile="light"] { background: var(--logo-light); }
  .logo[data-tile="mid"] { background: var(--logo-mid); }
  .logo img { max-width: 100%; max-height: 100%; object-fit: contain; }
  .offer-name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
