<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { graphql } from "$houdini";
  import { attempt } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import SettingField from "./SettingField.svelte";

  /** `plugin` is one of the Admin query's plugins. */
  let { open = $bindable(false), plugin } = $props();

  // The reloaded plugin comes back by id, so the Admin query repaints.
  const save = graphql(`
    mutation SetPluginSettings($plugin: String!, $values: [PluginSettingInput!]!) {
      setPluginSettings(pluginId: $plugin, values: $values) { id settings { ...PluginSettingFields } }
    }
  `);

  /** Changes by key: a string to set, null to clear. Untouched keys are absent. */
  let edits = $state({});
  let saving = $state(false);
  let settings = $derived(plugin?.settings ?? []);
  // A secret's empty field is one opened and left blank, not a clear.
  let values = $derived(
    Object.entries(edits)
      .filter(([key, value]) => !(value === "" && settings.find((s) => s.key === key)?.kind === "SECRET"))
      .map(([key, value]) => ({ key, value })),
  );

  $effect(() => {
    if (open) edits = {};
  });

  async function submit(event) {
    event.preventDefault();
    saving = true;
    const ok = await attempt(() => save.mutate({ plugin: plugin.id, values }), `${plugin.displayName} settings saved`);
    saving = false;
    if (ok) open = false;
  }
</script>

<Dialog bind:open title="{plugin?.displayName ?? 'Plugin'} settings" description="Saving reloads the plugin. A value set here wins over config.toml and secret files until you reset it." width={520}>
  <form id="plugin-settings" class="settings" onsubmit={submit}>
    {#each settings as setting (setting.key)}
      <SettingField {setting} bind:edits />
    {:else}
      <p class="faint">This plugin has no settings.</p>
    {/each}
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="plugin-settings" disabled={saving || !values.length}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .settings { display: grid; }
</style>
