<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import X from "phosphor-svelte/lib/X";
  import FolderPicker from "./FolderPicker.svelte";

  /**
   * Paths typed or picked from the server, one per row; a last empty row
   * takes the next. With `roots`, entries are exclusions relative to them.
   */
  let { values = $bindable([]), label, hint = "", placeholder = "", roots = null, pickerTitle = "Choose a folder", disabledHint = "" } = $props();

  let picking = $state(null);
  let pickerOpen = $state(false);
  let rows = $derived([...values, ""]);
  let unusable = $derived(roots !== null && !roots.length);

  function set(index, value) {
    const next = [...values];
    next[index] = value;
    values = next;
  }
  function remove(index) { values = values.filter((_, i) => i !== index); }
  // A cleared row other than the last goes once it loses focus, not mid-edit.
  function tidy(index) { if (index < values.length && !values[index].trim()) remove(index); }

  function browse(index) {
    picking = index;
    pickerOpen = true;
  }
  function picked(path) {
    if (values.some((value, i) => i !== picking && value.trim() === path)) {
      if (picking < values.length) remove(picking);
      return;
    }
    set(picking, path);
  }

  let start = $derived.by(() => {
    if (picking === null) return "";
    const own = rows[picking]?.trim();
    if (own) return roots ? joinTo(roots, own) : own;
    const last = values.at(-1)?.trim();
    return last && !roots ? last.replace(/[\\/][^\\/]*[\\/]?$/, "") || "/" : "";
  });
  const joinTo = (bases, path) => `${bases[0].replace(/[\\/]+$/, "")}/${path}`;
</script>

<div class="field" role="group" aria-label={label}>
  <span>{label}</span>
  <ul>
    {#each rows as value, index}
      <li>
        <input class="mono" {value} placeholder={index === values.length ? (values.length ? "Add another…" : placeholder) : ""} spellcheck="false" autocomplete="off" aria-label="{label} {index + 1}" oninput={(event) => set(index, event.currentTarget.value)} onblur={() => tidy(index)} />
        <button type="button" class="icon-btn sm" disabled={unusable} onclick={() => browse(index)} aria-label="Browse the server for {label.toLowerCase()} {index + 1}" title={unusable ? disabledHint : "Browse the server"}><FolderOpen size={17} /></button>
        {#if index < values.length}
          <button type="button" class="icon-btn sm" onclick={() => remove(index)} aria-label="Remove {value}"><X size={15} /></button>
        {:else}
          <span class="gap"></span>
        {/if}
      </li>
    {/each}
  </ul>
  {#if hint}<small>{hint}</small>{/if}
</div>

<FolderPicker bind:open={pickerOpen} title={pickerTitle} {start} roots={roots ?? []} onpick={picked} />

<style>
  ul { display: grid; gap: 6px; }
  li { display: flex; align-items: center; gap: 4px; }
  li input { flex: 1; min-width: 0; font-size: 0.86rem; }
  .gap { width: 32px; flex: none; }
  .icon-btn:disabled { opacity: 0.35; }
  small { font-weight: 400; color: var(--text-3); }
</style>
