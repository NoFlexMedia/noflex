<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { CreateSmartPlaylistStore, MusicRadioChoicesStore, RenameMusicPlaylistStore, UpdateSmartPlaylistStore, WorkFacetsStore } from "$houdini";
  import { fieldOf, fieldsFor } from "$lib/filterFields.js";
  import { fetchQuery, request } from "$lib/graphql.js";
  import { radioChoicesFromFacets, screaming, treeFromStored } from "$music/browse";
  import { attempt } from "$lib/ui.svelte.js";
  import { newGroup, newRule, pruned, ruleValues } from "$lib/workFilters.js";
  import RuleGroup from "$components/filters/RuleGroup.svelte";
  import { RuleEditor } from "$components/filters/ruleEditor.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /**
   * A smart playlist's title and rules: the tracks matching them, found as it's
   * played, so it follows the library. The conditions are the filters' own
   * builder over music's fields. `playlist` (with `smartRules`) edits one;
   * without it, a new one is made and opened. `onsaved` hears an edit land.
   */
  let { open = $bindable(false), playlist = null, onsaved = null } = $props();

  // Each section's fields together, so the picker heads each section once.
  const FIELDS = fieldsFor("music").map((field, index, all) => ({ field, at: all.findIndex((other) => other.section === field.section) * 100 + index })).sort((a, b) => a.at - b.at).map((entry) => entry.field);
  const SORTS = [
    { value: "DATE_ADDED_DESC", label: "Newest added" },
    { value: "TITLE_ASC", label: "Title A–Z" },
    { value: "YEAR_DESC", label: "Newest release" },
    { value: "YEAR_ASC", label: "Oldest release" },
    { value: "RANDOM", label: "Shuffled each time" },
  ];

  const editor = new RuleEditor(() => {});
  let title = $state("");
  let sort = $state("DATE_ADDED_DESC");
  let limit = $state("");
  let saving = $state(false);

  // Fill the form each time it opens: from the playlist, or a first condition to start from.
  $effect(() => {
    if (!open) return;
    title = playlist?.title ?? "";
    const stored = playlist?.smartRules;
    sort = stored?.sort ? screaming(stored.sort) : "DATE_ADDED_DESC";
    limit = stored?.limit ? String(stored.limit) : "";
    editor.tree = stored?.rules ? toTree(treeFromStored(stored.rules, (facet) => (FIELDS.some((field) => field.facet === facet) ? fieldOf(facet).operators : null))) : newGroup("ALL", [newRule("GENRE")]);
  });
  const toTree = (group) => newGroup(group.match, group.items.map((item) => ("items" in item ? toTree(item) : newRule(item.facet, item.op, item.inputs))));

  // Values to pick from: the tags tracks carry, and what the server lists for the rest.
  const choices = new MusicRadioChoicesStore();
  const facetValues = new WorkFacetsStore();
  $effect(() => { if (open) { fetchQuery(choices); fetchQuery(facetValues, { library: null, category: "MUSIC" }); } });
  let facets = $derived.by(() => {
    const map = new Map(($facetValues.data?.workFacets ?? []).map((entry) => [entry.facet, entry]));
    const tags = radioChoicesFromFacets($choices.data?.workFacets ?? []);
    for (const [facet, list] of [["GENRE", tags.genre], ["MOOD", tags.mood], ["STYLE", tags.style]]) {
      if (list.length) map.set(facet, { facet, truncated: false, values: list.map((choice) => ({ value: choice.value, label: choice.label, workCount: choice.count })) });
    }
    return map;
  });

  function input(group) {
    return {
      match: group.match,
      rules: group.items.flatMap((item) => (item.kind === "rule" ? [{ facet: item.facet, match: fieldOf(item.facet).operators.find((op) => op.id === item.op)?.match ?? "ANY", values: ruleValues(item) }] : [])),
      groups: group.items.flatMap((item) => (item.kind === "group" ? [input(item)] : [])),
    };
  }
  let meant = $derived(pruned(editor.tree));
  let limitValue = $derived(limit ? Math.max(1, Math.min(500, Math.round(Number(limit)) || 0)) : null);
  let ready = $derived(!!title.trim() && !!meant && !saving);

  async function save(event) {
    event?.preventDefault();
    if (!ready) return;
    saving = true;
    const rules = input(meant);
    const done = await attempt(async () => {
      if (playlist) {
        if (title.trim() !== playlist.title) await request(new RenameMusicPlaylistStore(), { id: playlist.id, title: title.trim() });
        await request(new UpdateSmartPlaylistStore(), { id: playlist.id, rules, sort, limit: limitValue, clearLimit: limitValue == null });
        return playlist.id;
      }
      const data = await request(new CreateSmartPlaylistStore(), { title: title.trim(), rules, sort, limit: limitValue });
      return data.createSmartPlaylist.id;
    }, playlist ? "Smart playlist saved" : "Smart playlist made");
    saving = false;
    if (!done) return;
    open = false;
    if (playlist) onsaved?.();
    else goto(`/music/playlists/${done}`);
  }
</script>

<Dialog bind:open title={playlist ? "Edit smart playlist" : "New smart playlist"} description="The tracks that match, found afresh each time it plays." width={760}>
  <form class="form" id="smart-playlist" onsubmit={save}>
    <label class="field">
      <span>Name</span>
      <span class="with-voice"><input class="input" bind:value={title} placeholder="Late-night ambient" maxlength="120" required /><VoiceButton bind:value={title} label="Name" /></span>
    </label>
    <div class="rules">
      <RuleGroup group={editor.tree} {editor} {facets} loading={$facetValues.fetching || $choices.fetching} fields={FIELDS} />
    </div>
    <div class="row">
      <label class="field grow">
        <span>Order</span>
        <Select bind:value={sort} items={SORTS} label="Order" />
      </label>
      <label class="field">
        <span>At most</span>
        <span class="with-unit"><input class="input" type="number" min="1" max="500" bind:value={limit} placeholder="All" aria-label="At most this many tracks" /><small>tracks</small></span>
      </label>
    </div>
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" type="submit" form="smart-playlist" disabled={!ready}>{#if saving}<span class="spinner sm"></span>{/if}{playlist ? "Save" : "Make playlist"}</button>
  {/snippet}
</Dialog>

<style>
  .form { display: grid; gap: 16px; }
  .field { display: grid; gap: 6px; color: var(--text-2); font-size: 0.86rem; font-weight: 600; }
  .field .input { width: 100%; }
  .rules { min-width: 0; overflow-x: auto; }
  .row { display: flex; gap: 14px; flex-wrap: wrap; align-items: end; }
  .grow { flex: 1 1 220px; }
  .with-unit { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-weight: 500; }
  .with-unit .input { width: 110px; }
</style>
