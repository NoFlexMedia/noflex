<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import PlugsConnected from "phosphor-svelte/lib/PlugsConnected";
  import Plus from "phosphor-svelte/lib/Plus";
  import Pulse from "phosphor-svelte/lib/Pulse";
  import Trash from "phosphor-svelte/lib/Trash";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import { AcquisitionConnectionsStore, graphql } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { serviceError } from "$lib/requests.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import SettingField from "./SettingField.svelte";

  /** `plugin` is one of the Admin query's plugins, with a `connectionSchema`. */
  let { open = $bindable(false), plugin } = $props();

  // The reloaded plugin comes back by id, so the Admin query repaints its connections.
  const saveConnection = graphql(`
    mutation SavePluginConnection($plugin: String!, $connection: PluginConnectionInput!) {
      savePluginConnection(pluginId: $plugin, connection: $connection) { id connections { id name values { ...PluginSettingFields } } }
    }
  `);
  const deleteConnection = graphql(`
    mutation DeletePluginConnection($plugin: String!, $id: String!) {
      deletePluginConnection(pluginId: $plugin, id: $id) { id connections { id name values { ...PluginSettingFields } } }
    }
  `);

  let schema = $derived(plugin?.connectionSchema);
  let connections = $derived(plugin?.connections ?? []);
  let testable = $derived(!!plugin?.hooks.includes("ACQUISITION"));
  let label = $derived(schema?.label ?? "Connection");

  // ---- the form: a new connection (id null) or a change to one -----------------
  let editing = $state(null);
  let edits = $state({});
  let saving = $state(false);
  let fields = $derived(editing ? (editing.id ? connections.find((c) => c.id === editing.id)?.values ?? [] : schema.fields) : []);
  let values = $derived(Object.entries(edits).filter(([key, value]) => !(value === "" && fields.find((f) => f.key === key)?.kind === "SECRET")).map(([key, value]) => ({ key, value })));
  // A required field with a default needs nothing typed.
  let missing = $derived(fields.filter((field) => field.required && !field.default && !field.isSet && !(edits[field.key] ?? "").length));

  $effect(() => { if (!open) { editing = null; tests = {}; } });
  function startEdit(connection) {
    edits = {};
    editing = connection ? { id: connection.id, name: connection.name } : { id: null, name: "" };
  }

  async function submit(event) {
    event.preventDefault();
    saving = true;
    const result = await attempt(() => saveConnection.mutate({ plugin: plugin.id, connection: { id: editing.id, name: editing.name.trim(), values } }), editing.id ? `${editing.name.trim()} saved` : `${editing.name.trim()} added`);
    saving = false;
    if (!result) return;
    const saved = result.data.savePluginConnection.connections.find((c) => c.name === editing.name.trim());
    editing = null;
    if (saved && testable) void test(saved);
  }

  async function remove(connection) {
    if (!(await confirmAction({ title: `Delete ${connection.name}?`, message: "Its secrets go with it, and routes that send requests to it stop matching until you change them.", confirmLabel: "Delete", danger: true }))) return;
    await attempt(() => deleteConnection.mutate({ plugin: plugin.id, id: connection.id }), `${connection.name} deleted`);
  }

  // ---- testing: ask the service now --------------------------------------------
  let tests = $state({});
  async function test(connection) {
    tests = { ...tests, [connection.id]: { busy: true } };
    try {
      const data = await request(new AcquisitionConnectionsStore(), { fresh: true });
      const found = data.acquisitionConnections.find((c) => c.pluginId === plugin.id && c.connectionId === connection.id);
      tests = { ...tests, [connection.id]: found ? { ok: !found.error, version: [found.service, found.version].filter(Boolean).join(" "), error: serviceError(found.error), warnings: found.warnings } : { ok: false, error: "The plugin didn’t report this connection. It may still be reloading; try again in a moment." } };
    } catch (cause) {
      tests = { ...tests, [connection.id]: { ok: false, error: cause.message } };
    }
  }
  const summary = (connection) => connection.values.filter((v) => v.kind === "URL" || v.key === "url" || v.key === "host").map((v) => v.value).find(Boolean) ?? "";
</script>

<Dialog bind:open variant="sheet" width={560} title="{label}s" description={schema?.description ?? "Each connection is one server of this service. Saving reloads the plugin."}>
  {#if editing}
    <form id="connection-form" class="settings" onsubmit={submit}>
      <div class="name field">
        <label for="connection-name">Name</label>
        <input id="connection-name" class="input" bind:value={editing.name} required maxlength="80" placeholder={plugin?.displayName ?? ""} />
        <small>What routes and requests call it.</small>
      </div>
      {#each fields as setting (setting.key)}
        <SettingField {setting} bind:edits idPrefix="connection-field" keepRequired />
      {/each}
    </form>
  {:else if !connections.length}
    <State compact icon={PlugsConnected} title="No {label}s yet" message="Add one with its address and key, and requests can be routed to it.">
      <button class="btn sm primary" onclick={() => startEdit(null)}><Plus size={14} />Add {label}</button>
    </State>
  {:else}
    <ul class="connections">
      {#each connections as connection (connection.id)}
        {@const result = tests[connection.id]}
        <li>
          <div class="row">
            <span class="what"><strong>{connection.name}</strong>{#if summary(connection)}<small class="mono">{summary(connection)}</small>{/if}</span>
            {#if testable}<button class="btn ghost sm" onclick={() => test(connection)} disabled={result?.busy}>{#if result?.busy}<span class="spinner sm"></span>{:else}<Pulse size={14} />{/if}Test</button>{/if}
            <button class="icon-btn sm" aria-label="Edit {connection.name}" onclick={() => startEdit(connection)}><PencilSimple size={15} /></button>
            <button class="icon-btn sm" aria-label="Delete {connection.name}" onclick={() => remove(connection)}><Trash size={15} /></button>
          </div>
          {#if result && !result.busy}
            <p class="result" class:bad={!result.ok} role="status">
              {#if result.ok}<CheckCircle size={15} weight="fill" />Connected{#if result.version} · {result.version}{/if}{:else}<WarningCircle size={15} weight="fill" />{result.error}{/if}
            </p>
            {#each result.warnings ?? [] as warning}<p class="result warn">{warning}</p>{/each}
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
  {#snippet footer()}
    {#if editing}
      <button class="btn ghost" onclick={() => (editing = null)}>Back</button>
      <button class="btn primary" form="connection-form" disabled={saving || !editing.name.trim() || (!editing.id && missing.length > 0)}>{#if saving}<span class="spinner sm"></span>{/if}{editing.id ? "Save" : "Add"}</button>
    {:else}
      <button class="btn ghost" onclick={() => (open = false)}>Done</button>
      {#if connections.length && connections.length < (schema?.max ?? 1)}<button class="btn primary" onclick={() => startEdit(null)}><Plus size={14} />Add {label}</button>{/if}
    {/if}
  {/snippet}
</Dialog>

<style>
  .settings { display: grid; }
  .name { padding-bottom: 14px; }
  .name label { font-size: 0.9rem; font-weight: 600; color: var(--text); }
  .connections { display: grid; gap: 4px; }
  .connections li { padding: 12px 4px; border-top: 1px solid var(--line); }
  .connections li:first-child { border-top: 0; }
  .row { display: flex; align-items: center; gap: 8px; }
  .what { flex: 1; display: grid; gap: 2px; min-width: 0; }
  .what strong { font-weight: 600; }
  .what small { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .result { display: flex; align-items: flex-start; gap: 7px; margin-top: 8px; font-size: 0.84rem; color: var(--success); }
  .result :global(svg) { flex: none; margin-top: 2px; }
  .result.bad { color: var(--danger); }
  .result.warn { color: var(--warning); }
</style>
