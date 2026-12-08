<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { applies, choicesFor, settle, withValue } from "$lib/acquisitionOptions.js";
  import Chip from "$components/ui/Chip.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * A connection's own options as it describes them, for a route, a request
   * or an administrator's change: `fields` is its `options`, `values` what's
   * chosen by key, `scope` the kinds and quality they're for. Drawn as
   * siblings, so they sit in the caller's `.form-grid`. Leaving one unset
   * leaves it to the connection, so every field can go back to that.
   */
  let { fields = [], values = $bindable({}), scope = { kinds: [], quality: null }, idPrefix = "option" } = $props();

  let shown = $derived(fields.filter((field) => applies(field, scope)));

  const set = (key, list) => { values = settle(fields, withValue(values, key, list), scope); };
  const toggle = (key, value) => {
    const now = values[key] ?? [];
    set(key, now.includes(value) ? now.filter((other) => other !== value) : [...now, value]);
  };
  const hint = (choice) => [choice.detail, choice.isDefault ? "default" : ""].filter(Boolean).join(" · ") || undefined;
  function selectItems(choices) {
    const seen = new Set([""]);
    const items = [{ value: "", label: "Its default" }];
    for (const choice of choices) {
      if (seen.has(choice.value)) continue;
      seen.add(choice.value);
      items.push({ value: choice.value, label: choice.label, hint: hint(choice) });
    }
    return items;
  }
</script>

{#each shown as field, fieldIndex (`${field.key}\0${fieldIndex}`)}
  {@const choices = choicesFor(fields, field, values, scope)}
  {@const chosen = values[field.key] ?? []}
  {#if field.kind === "MULTI_CHOICE"}
    {#if choices.length}
      <div class="field wide" role="group" aria-labelledby="{idPrefix}-{field.key}">
        <span id="{idPrefix}-{field.key}">{field.label}</span>
        <div class="chips">
          {#each choices as choice, choiceIndex (`${choice.parent ?? ""}\0${choice.value}\0${choiceIndex}`)}
            <Chip label={choice.label} size="regular" selected={chosen.includes(choice.value)} title={choice.detail ?? undefined} onclick={() => toggle(field.key, choice.value)} />
          {/each}
          {#if !chosen.length}<span class="faint none">its default</span>{/if}
        </div>
        {#if field.description}<small>{field.description}</small>{/if}
      </div>
    {/if}
  {:else if field.kind === "SWITCH"}
    <label class="field">{field.label}<Select value={chosen[0] ?? ""} label={field.label} items={[{ value: "", label: "Its default" }, { value: "true", label: "Yes" }, { value: "false", label: "No" }]} onchange={(value) => set(field.key, value ? [value] : [])} />{#if field.description}<small>{field.description}</small>{/if}</label>
  {:else if field.kind === "TEXT"}
    <label class="field">{field.label}<input value={chosen[0] ?? ""} placeholder="Its default" spellcheck="false" oninput={(event) => set(field.key, event.currentTarget.value.trim() ? [event.currentTarget.value] : [])} />{#if field.description}<small>{field.description}</small>{/if}</label>
  {:else if choices.length}
    <label class="field">{field.label}<Select value={chosen[0] ?? ""} label={field.label} items={selectItems(choices)} onchange={(value) => set(field.key, value ? [value] : [])} />{#if field.description}<small>{field.description}</small>{/if}</label>
  {/if}
{/each}

<style>
  .wide { grid-column: 1 / -1; }
  .chips { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .none { font-size: 0.82rem; font-weight: 400; }
</style>
