<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { SHORTCUT_GROUPS, shortcutsHelp } from "$lib/shortcuts.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";

  /** Every keyboard shortcut, opened with `?` or from Now playing. `portal` mounts it over a full-screen view. */
  let { portal = undefined } = $props();
</script>

<Dialog bind:open={shortcutsHelp.open} title="Keyboard shortcuts" description="None of them fire while you’re typing in a field." width={520} {portal}>
  <div class="groups">
    {#each SHORTCUT_GROUPS as group (group.title)}
      <section>
        <h3>{group.title}</h3>
        <dl>
          {#each group.items as item (item.label)}
            <div class="row"><dt>{#each item.keys as key, index (key)}{#if index}<span class="plus">+</span>{/if}<kbd>{key}</kbd>{/each}</dt><dd>{item.label}</dd></div>
          {/each}
        </dl>
      </section>
    {/each}
  </div>
</Dialog>

<style>
  .groups { display: grid; gap: 18px; }
  h3 { font-size: 0.78rem; font-weight: 650; letter-spacing: 0.06em; text-transform: uppercase; color: var(--text-3); margin-bottom: 6px; }
  dl { display: grid; gap: 2px; }
  .row { display: grid; grid-template-columns: 150px minmax(0, 1fr); align-items: center; gap: 12px; padding: 5px 0; }
  dt { display: flex; align-items: center; gap: 4px; }
  dd { color: var(--text-2); font-size: 0.9rem; }
  kbd { display: inline-grid; place-items: center; min-width: 26px; height: 24px; padding: 0 7px; border-radius: 6px; background: var(--surface-2); border: 1px solid var(--line); color: var(--text); font-size: 0.78rem; }
  .plus { color: var(--text-3); font-size: 0.78rem; }
</style>
