<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { complete, draftFromStored, draftInput, ruleSummary, SMART_FIELDS, SMART_LIMIT_MAX, SMART_SORTS, smartField, type Match, type SmartDraft, type SmartRule } from "$music/smart";
  import { CREATE_SMART_PLAYLIST, MUSIC_TRACK_FACETS, RENAME_MUSIC_PLAYLIST, UPDATE_SMART_PLAYLIST } from "$lib/graphql/documents.js";
  import { createQuery, request } from "$lib/graphql.svelte.js";
  import { askText } from "$lib/textPrompt.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import Sheet, { type SheetChoice } from "$components/Sheet.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import { SHEET_PAD, SHEET_WIDTH } from "$theme";

  /**
   * A smart playlist's name and conditions, set with the remote: each
   * condition a row that reads as it's meant ("Genre is any of Ambient"), and
   * OK on it walks through its field, how it matches and its values, one page
   * of the sheet at a time. Conditions the web nested into groups are kept as
   * they are and only counted here. `playlist` edits one; without it a new one
   * is made and `onSaved` hears its id.
   */
  let { playlist = null, onSaved, onDismiss }: {
    playlist?: { id: string; title: string; smartRules?: unknown } | null;
    onSaved: (id: string) => void;
    onDismiss: () => void;
  } = $props();
  const WIDTH = SHEET_WIDTH - 2 * SHEET_PAD;

  let title = $state(untrack(() => playlist?.title ?? ""));
  let draft = $state.raw<SmartDraft>(untrack(() => draftFromStored(playlist?.smartRules ?? null)));
  type Page = "main" | "field" | "match" | "values" | "order" | "limit";
  let page = $state<Page>("main");
  /** The condition being edited: its place in `draft.rules` (one past the end for a new one). */
  let editing = $state(0);
  let saving = $state(false);
  /** The row the main page comes back to, so a change lands where it was made. */
  let focusId = $state("smart-name");

  // The values tracks carry, for picking: genres, moods, styles and decades.
  const facets = createQuery(MUSIC_TRACK_FACETS, () => ({} as never));
  const valuesOf = (facet: string): { value: string; label: string }[] => {
    const field = smartField(facet);
    if (field?.fixed) return [...field.fixed];
    return (facets.data()?.workFacets.find((entry) => entry.facet === facet)?.values ?? []).map((value) => ({ value: value.value, label: value.label }));
  };
  const labelOf = (facet: string, value: string) => valuesOf(facet).find((each) => each.value === value)?.label ?? value;

  const rule = $derived<SmartRule>(draft.rules[editing] ?? { facet: "GENRE", match: "ANY", values: [] });
  const field = $derived(smartField(rule.facet) ?? SMART_FIELDS[0]!);
  function put(next: SmartRule) {
    const rules = [...draft.rules];
    rules[editing] = next;
    draft = { ...draft, rules };
  }

  const stepLabel = (facet: string, step: number) =>
    facet === "MIN_USER_RATING" ? `${step / 2} ${step === 2 ? "star" : "stars"}` : facet === "MIN_PLAYS" ? `${step} ${step === 1 ? "play" : "plays"}` : `${step} ${step === 1 ? "day" : "days"}`;
  const LIMITS = [25, 50, 100, 250, SMART_LIMIT_MAX];

  const choices = $derived.by((): SheetChoice[] => {
    switch (page) {
      case "field": return [
        ...SMART_FIELDS.map((each) => ({ value: each.facet, label: each.label, on: editing < draft.rules.length && each.facet === rule.facet, more: each.input !== "flag" || each.operators.length > 1 })),
        ...(editing < draft.rules.length ? [{ value: "remove", label: "Remove this condition" }] : []),
      ];
      case "match": return field.operators.map((operator) => ({ value: operator.match, label: `${field.label} ${operator.label}`, on: operator.match === rule.match }));
      case "values": {
        if (field.input === "number" || field.input === "days") return (field.steps ?? []).map((step) => ({ value: String(step), label: stepLabel(field.facet, step), on: rule.values[0] === String(step) }));
        const list = valuesOf(field.facet);
        if (!list.length) return [{ value: "done", label: facets.data() ? "Nothing to pick from yet" : "Loading…" }];
        return [{ value: "done", label: "Done", hint: rule.values.length ? `${rule.values.length} picked` : "Pick one or more", on: false },
          ...list.map((each) => ({ value: each.value, label: each.label, on: rule.values.includes(each.value) }))];
      }
      case "order": return SMART_SORTS.map((sort) => ({ value: sort.value, label: sort.label, on: sort.value === draft.sort }));
      case "limit": return [{ value: "all", label: "All that match", on: draft.limit == null }, ...LIMITS.map((count) => ({ value: String(count), label: `${count} tracks`, on: draft.limit === count }))];
      default: return [];
    }
  });

  /** On from the field: how it matches when there's a choice, then its values. */
  function afterMatch() {
    if (field.input === "flag") page = "main";
    else if (field.input === "text") {
      page = "main";
      // Once the main page is back, so the keyboard returns focus to it.
      setTimeout(() => askText({ title: field.label, detail: "As tracks credit them; case doesn’t matter.", placeholder: "An artist’s name", value: rule.values[0] ?? "", done: (text) => put({ ...rule, values: [text] }) }));
    } else page = "values";
  }

  function pick(value: string) {
    switch (page) {
      case "field": {
        if (value === "remove") { draft = { ...draft, rules: draft.rules.filter((_, index) => index !== editing) }; focusId = "smart-add"; page = "main"; return; }
        const next = smartField(value)!;
        if (editing >= draft.rules.length || rule.facet !== value) put({ facet: value, match: next.operators[0]!.match as Match, values: [] });
        if (next.operators.length > 1) page = "match"; else afterMatch();
        return;
      }
      case "match": put({ ...rule, match: value as Match }); afterMatch(); return;
      case "values":
        if (field.input === "pick") {
          if (value === "done") { page = "main"; return; }
          put({ ...rule, values: rule.values.includes(value) ? rule.values.filter((each) => each !== value) : [...rule.values, value] });
        } else { put({ ...rule, values: [value] }); page = "main"; }
        return;
      case "order": draft = { ...draft, sort: value }; page = "main"; return;
      case "limit": draft = { ...draft, limit: value === "all" ? null : Number(value) }; page = "main"; return;
    }
  }

  function edit(index: number) { editing = index; focusId = `smart-rule-${Math.min(index, draft.rules.length)}`; page = "field"; }
  function name(then?: () => void) {
    askText({ title: "Name", placeholder: "Late-night ambient", value: title, done: (text) => { title = text; then?.(); } });
  }

  async function save() {
    const input = draftInput(draft);
    if (!input) { toast("Add a condition with something picked first."); return; }
    if (!title.trim()) { name(() => void save()); return; }
    if (saving) return;
    saving = true;
    try {
      const rules = input.rules as never;
      const sort = input.sort as never;
      if (playlist) {
        if (title.trim() !== playlist.title) await request(RENAME_MUSIC_PLAYLIST, { id: playlist.id, title: title.trim() });
        await request(UPDATE_SMART_PLAYLIST, { id: playlist.id, rules, sort, limit: input.limit, clearLimit: input.limit == null });
        toast("Smart playlist saved", "success");
        onSaved(playlist.id);
      } else {
        const data = await request(CREATE_SMART_PLAYLIST, { title: title.trim(), rules, sort, limit: input.limit });
        toast("Smart playlist made", "success");
        onSaved(data.createSmartPlaylist.id);
      }
    } catch (cause) {
      toast(cause instanceof Error ? cause.message : String(cause), "error");
    } finally {
      saving = false;
    }
  }

  const sortLabel = $derived(SMART_SORTS.find((sort) => sort.value === draft.sort)?.label ?? "Newest added");
  const pageTitle = $derived(page === "field" ? "Condition" : page === "match" ? field.label : page === "values" ? field.label : page === "order" ? "Order" : page === "limit" ? "At most" : playlist ? "Edit smart playlist" : "New smart playlist");
  const kept = $derived(draft.groups.length);
</script>

<Sheet title={pageTitle} subtitle={page === "main" ? "The tracks that match, found afresh each time it plays" : page === "values" && field.input === "pick" ? "OK picks or drops one; Done when you’re finished" : undefined}
  {page} choices={page === "main" ? undefined : choices} value={page === "values" && field.input === "pick" ? "done" : choices.find((choice) => choice.on)?.value}
  onPick={pick} onDismiss={() => { if (page !== "main") page = "main"; else onDismiss(); }}>
  <SettingsRow id="smart-name" width={WIDTH} label="Name" value={title || "Not named yet"} autofocus={focusId === "smart-name"} onPress={() => { focusId = "smart-name"; name(); }} />
  <SettingsRow id="smart-match" width={WIDTH} label="Match" value={draft.match === "ALL" ? "All conditions" : "Any condition"}
    onPress={() => { draft = { ...draft, match: draft.match === "ALL" ? "ANY" : "ALL" }; }} />
  {#each draft.rules as each, index (index)}
    <SettingsRow id={`smart-rule-${index}`} width={WIDTH} label={ruleSummary(each, labelOf)} detail={complete(each) ? undefined : "Nothing picked yet"} more autofocus={focusId === `smart-rule-${index}`} onPress={() => edit(index)} />
  {/each}
  {#if kept}
    <SettingsRow width={WIDTH} label={`${kept} more ${kept === 1 ? "group" : "groups"} of conditions`} detail="Set on the web, and kept as they are" onPress={() => {}} />
  {/if}
  <SettingsRow id="smart-add" width={WIDTH} label="Add condition" icon="plus" autofocus={focusId === "smart-add"} onPress={() => edit(draft.rules.length)} />
  <SettingsRow id="smart-order" width={WIDTH} label="Order" value={sortLabel} more autofocus={focusId === "smart-order"} onPress={() => { focusId = "smart-order"; page = "order"; }} />
  <SettingsRow id="smart-limit" width={WIDTH} label="At most" value={draft.limit == null ? "All" : `${draft.limit} tracks`} more autofocus={focusId === "smart-limit"} onPress={() => { focusId = "smart-limit"; page = "limit"; }} />
  <SettingsRow id="smart-save" width={WIDTH} label={saving ? "Saving…" : playlist ? "Save" : "Make playlist"} icon="check" autofocus={focusId === "smart-save"} onPress={() => { focusId = "smart-save"; void save(); }} />
</Sheet>
