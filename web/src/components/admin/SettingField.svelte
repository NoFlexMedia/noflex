<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import Select from "$components/ui/Select.svelte";

  /**
   * One field of a plugin's settings or a connection, drawn from its schema.
   * `edits` holds changes by key: a string to set, null to clear; untouched
   * keys are absent. A secret is never shown, only set or replaced.
   * `keepRequired`: a required field has nothing to fall back on, so it can't be reset.
   */
  let { setting, edits = $bindable(), idPrefix = "plugin-setting", keepRequired = false } = $props();

  const SOURCE = { ADMIN: "Set here", CONFIG: "From config.toml", DEFAULT: "Default", UNSET: "Not set" };
  let id = $derived(`${idPrefix}-${setting.key}`);
  let edited = $derived(setting.key in edits);
  let typing = $derived(edited && edits[setting.key] !== null);
  let secret = $derived(setting.kind === "SECRET");
  let status = $derived.by(() => {
    if (!edited) return secret && setting.source === "CONFIG" ? "From a secret file" : SOURCE[setting.source];
    if (edits[setting.key] === null) return secret ? "Clears on save" : "Falls back on save";
    return "Changed";
  });
  let current = $derived(edited ? (edits[setting.key] ?? "") : (setting.value ?? ""));
  let choices = $derived.by(() => {
    const seen = new Set(setting.required ? [] : [""]);
    const items = setting.required ? [] : [{ value: "", label: "Not set" }];
    for (const choice of setting.choices) {
      if (seen.has(choice)) continue;
      seen.add(choice);
      items.push({ value: choice, label: choice });
    }
    return items;
  });
  const edit = (value) => (edits = { ...edits, [setting.key]: value });
  function undo() {
    const { [setting.key]: _, ...rest } = edits;
    edits = rest;
  }
</script>

<div class="setting">
  <div class="head">
    <label for={id}>{setting.label}{#if setting.required}<span class="faint required">Required</span>{/if}</label>
    <span class="status" class:changed={edited}>{status}</span>
  </div>
  {#if setting.description}<small class="hint">{setting.description}</small>{/if}
  <div class="control">
    {#if setting.kind === "BOOLEAN"}
      <input {id} type="checkbox" class="switch" checked={current === "true"} onchange={(event) => edit(String(event.currentTarget.checked))} />
    {:else if setting.kind === "CHOICE"}
      <div class="grow"><Select {id} value={current} items={choices} label={setting.label} placeholder="Not set" onchange={(value) => edit(value)} /></div>
    {:else if secret && !typing}
      <button {id} type="button" class="btn sm" onclick={() => edit("")}>{setting.isSet ? "Replace" : "Set"}</button>
    {:else if secret}
      <!-- svelte-ignore a11y_autofocus -->
      <input {id} class="input grow" type="password" autocomplete="new-password" spellcheck="false" placeholder="New {setting.label.toLowerCase()}" value={edits[setting.key]} oninput={(event) => edit(event.currentTarget.value)} autofocus />
    {:else}
      <input
        {id}
        class="input grow"
        type={setting.kind === "URL" ? "url" : "text"}
        inputmode={setting.kind === "INTEGER" ? "numeric" : undefined}
        spellcheck="false"
        value={current}
        placeholder={setting.default ?? ""}
        oninput={(event) => edit(event.currentTarget.value)}
      />
    {/if}
    {#if edited}
      <button type="button" class="btn ghost sm" onclick={undo}>Undo</button>
    {:else if setting.source === "ADMIN" && !(keepRequired && setting.required)}
      <button type="button" class="btn ghost sm" title={secret ? "Clear the value set here" : "Use config.toml or the default again"} onclick={() => edit(null)}><ArrowCounterClockwise size={14} />{secret ? "Clear" : "Reset"}</button>
    {/if}
  </div>
</div>

<style>
  .setting { display: grid; gap: 6px; padding: 14px 0; border-top: 1px solid var(--line); }
  .setting:first-child { border-top: 0; padding-top: 0; }
  .setting:last-child { padding-bottom: 0; }
  .head { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: 4px 12px; }
  .head label { font-size: 0.9rem; font-weight: 600; color: var(--text); }
  .required { margin-left: 8px; font-size: 0.78rem; font-weight: 500; }
  .status { font-size: 0.78rem; color: var(--text-3); white-space: nowrap; }
  .status.changed { color: var(--accent); }
  .hint { font-size: 0.82rem; color: var(--text-3); }
  .control { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-top: 2px; }
  .grow { flex: 1 1 220px; min-width: 0; }
</style>
