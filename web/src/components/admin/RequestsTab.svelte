<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import Segmented from "$components/ui/Segmented.svelte";
  import RequestList from "./requests/RequestList.svelte";
  import RequestSettings from "./requests/RequestSettings.svelte";
  import RoutesEditor from "./requests/RoutesEditor.svelte";

  /** `admin` is the page's Admin store, for its users and libraries. */
  let { admin, navigate } = $props();

  const VIEWS = ["queue", "all", "routes", "settings"];
  let view = $derived(VIEWS.includes(page.url.searchParams.get("view") ?? "") ? page.url.searchParams.get("view") : "queue");
  let waiting = $state(null);
  let users = $derived($admin.data?.users ?? []);
  let libraries = $derived($admin.data?.libraries ?? []);

  function setView(next) {
    const params = new URLSearchParams(page.url.searchParams);
    if (next === "queue") params.delete("view"); else params.set("view", next);
    goto(`?${params}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
</script>

<div class="views">
  <Segmented value={view} onchange={setView} label="Requests" items={[
    { value: "queue", label: waiting ? `To approve · ${waiting}` : "To approve" },
    { value: "all", label: "All requests" },
    { value: "routes", label: "Routes" },
    { value: "settings", label: "Settings" },
  ]} />
</div>

{#key view}
  <div class="view">
    {#if view === "queue"}
      <RequestList queue {users} oncount={(n) => (waiting = n)} />
    {:else if view === "all"}
      <RequestList {users} />
    {:else if view === "routes"}
      <RoutesEditor {users} {libraries} {navigate} />
    {:else}
      <RequestSettings />
    {/if}
  </div>
{/key}

<style>
  .views { margin-bottom: 22px; }
  .view { animation: fade-up 300ms var(--ease-out); }
</style>
