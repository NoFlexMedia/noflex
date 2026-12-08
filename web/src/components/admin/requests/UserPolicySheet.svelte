<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { RequestSettingsStore, SetUserRequestPolicyStore, UserRequestPolicyStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import Dialog from "$components/ui/Dialog.svelte";
  import PolicyFields, { SWITCHES } from "./PolicyFields.svelte";
  import { quota } from "./RequestSettings.svelte";

  /** What one user may discover and request, over the defaults. */
  let { open = $bindable(false), user = null } = $props();

  let form = $state(null);
  let defaults = $state(null);
  let error = $state("");
  let saving = $state(false);
  const BOOLEANS = [...SWITCHES.map((field) => field.key), "unlimited"];

  const asForm = (policy) => ({
    ...Object.fromEntries(BOOLEANS.map((key) => [key, policy[key] == null ? "default" : policy[key] ? "on" : "off"])),
    movieQuota: policy.movieQuota == null ? "" : String(policy.movieQuota),
    seriesQuota: policy.seriesQuota == null ? "" : String(policy.seriesQuota),
    quotaDays: policy.quotaDays == null ? "" : String(policy.quotaDays),
  });

  let userId = $derived(user?.id);
  $effect(() => {
    if (!open || !userId) return;
    const id = userId;
    form = null; error = "";
    Promise.all([request(new UserRequestPolicyStore(), { user: id }), request(new RequestSettingsStore())]).then(([data, settings]) => {
      if (userId !== id) return;
      defaults = settings.requestSettings.defaults;
      form = asForm(data.userRequestPolicy);
    }, (cause) => { error = cause.message; });
  });

  function input() {
    const tri = (value) => (value === "default" ? null : value === "on");
    return {
      ...Object.fromEntries(BOOLEANS.map((key) => [key, tri(form[key])])),
      movieQuota: quota(form.movieQuota),
      seriesQuota: quota(form.seriesQuota),
      quotaDays: quota(form.quotaDays),
    };
  }

  async function save(event) {
    event.preventDefault();
    saving = true;
    const result = await attempt(() => request(new SetUserRequestPolicyStore(), { user: user.id, policy: input() }), `Saved what ${user.name} may request`);
    saving = false;
    if (result) open = false;
  }
  async function clear() {
    if (!(await confirmAction({ title: `Use the defaults for ${user.name}?`, message: "Everything set here for them goes, and they follow what everyone may do.", confirmLabel: "Use the defaults" }))) return;
    if (await attempt(() => request(new SetUserRequestPolicyStore(), { user: user.id, policy: null }), `${user.name} follows the defaults`)) open = false;
  }
</script>

<Dialog bind:open variant="sheet" width={560} title="Requests for {user?.name ?? ''}" description="Anything left on Default follows what everyone may do, set in Requests → Settings.">
  {#if error}
    <p class="error" role="alert">{error}</p>
  {:else if !form}
    <div class="stack" aria-busy="true">{#each Array(6) as _}<div class="skeleton row"></div>{/each}</div>
  {:else}
    <form id="user-policy" onsubmit={save}><PolicyFields bind:policy={form} {defaults} /></form>
  {/if}
  {#snippet footer()}
    <button class="btn ghost" onclick={clear} disabled={!form}>Use the defaults</button>
    <span class="spacer"></span>
    <button class="btn ghost" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" form="user-policy" disabled={!form || saving}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
  {/snippet}
</Dialog>

<style>
  .error { color: var(--danger); }
  .skeleton.row { height: 38px; border-radius: 10px; }
</style>
