<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import Tray from "phosphor-svelte/lib/Tray";
  import { untrack } from "svelte";
  import { page } from "$app/state";
  import { MyRequestsStore, RequestPreferencesStore, SetRequestPreferencesStore } from "$houdini";
  import { failure, fetchQuery, nextPage, refetch, request } from "$lib/graphql.js";
  import { discovery, OPEN_STATUSES, requestPushes } from "$lib/requests.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import State from "$components/State.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import RequestCard from "$components/discover/RequestCard.svelte";

  const store = new MyRequestsStore();
  let show = $state("open");
  let statuses = $derived(show === "open" ? OPEN_STATUSES : []);
  $effect(() => { fetchQuery(store, { statuses }); });
  let requests = $derived(($store.data?.myRequests.edges ?? []).map((edge) => edge.node));

  // Pushed changes land in the cache on their own; a request this list hasn't
  // seen (made on another device, or one moving out of "open") reads it again.
  let seenPush = requestPushes();
  $effect(() => {
    const version = requestPushes();
    if (version === seenPush) return;
    seenPush = version;
    untrack(() => refetch(store));
  });

  // Shown only where the viewer's policy lets the watchlist request for them.
  let preferences = $state(null);
  $effect(() => { request(new RequestPreferencesStore()).then((data) => (preferences = data.requestPreferences), () => {}); });
  async function setWatchlist(on) {
    const before = preferences;
    preferences = { ...preferences, watchlist: on };
    const result = await attempt(() => request(new SetRequestPreferencesStore(), { watchlist: on }), on ? "Titles you add to your Watchlist are requested for you" : "Your Watchlist no longer requests for you");
    preferences = result ? result.setRequestPreferences : before;
  }

  let focused = $derived(page.url.searchParams.get("request"));
  $effect(() => {
    if (!focused || !requests.length) return;
    if (!requests.some((req) => req.id === focused) && show === "open") { show = "all"; return; }
    requestAnimationFrame(() => document.getElementById(`request-${focused}`)?.scrollIntoView({ block: "center", behavior: "smooth" }));
  });
</script>

{#if preferences?.watchlistAllowed}
  <label class="toggle watchlist panel"><input type="checkbox" class="switch" checked={preferences.watchlist} onchange={(event) => setWatchlist(event.currentTarget.checked)} /><span><strong>Request what I add to my Watchlist</strong><small>Titles you add are requested for you, as if you’d asked. Taking one off withdraws its request while it still waits for approval.</small></span></label>
{/if}

<div class="head">
  <Segmented bind:value={show} label="Show" items={[{ value: "open", label: "On their way" }, { value: "all", label: "All" }]} />
  {#if discovery.enabled}<a class="btn sm ghost" href="/discover">Find more in Discover<CaretRight size={14} /></a>{/if}
</div>

{#if $store.fetching && !$store.data}
  <ul class="requests" aria-busy="true">{#each Array(3) as _}<li class="panel skel"><span class="skeleton poster"></span><span class="lines"><span class="skeleton l1"></span><span class="skeleton l2"></span><span class="skeleton l3"></span></span></li>{/each}</ul>
{:else if failure($store) && !$store.data}
  <State kind="error" title="Your requests didn’t load" message={failure($store)} action={() => refetch(store)} />
{:else if !requests.length}
  <div class="panel empty-panel">
    <State compact icon={Tray} title={show === "open" ? "Nothing on its way" : "You haven’t asked for anything yet"} message={discovery.enabled ? "Request a film or series from its page in Discover or search, and you can follow it here until it’s ready to watch." : "Requests aren’t turned on for you on this server."}>
      {#if show === "open"}<button class="btn sm" onclick={() => (show = "all")}>Show all requests</button>{/if}
    </State>
  </div>
{:else}
  <ul class="requests stagger">
    {#each requests as req, index (req.id)}
      <li id="request-{req.id}" style:--i={index}><RequestCard request={req} focused={req.id === focused} /></li>
    {/each}
  </ul>
  {#if $store.pageInfo?.hasNextPage}<div class="more"><button class="btn sm" onclick={() => attempt(() => nextPage(store))}>Show older</button></div>{/if}
{/if}

<style>
  .watchlist { margin-bottom: 18px; padding: 14px 16px; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; margin-bottom: 18px; }
  .requests { display: grid; gap: 12px; max-width: 920px; }
  .skel { display: flex; gap: 16px; }
  .skel .poster { width: 64px; aspect-ratio: 2 / 3; border-radius: 9px; flex: none; }
  .lines { flex: 1; display: grid; gap: 10px; align-content: start; }
  .l1 { height: 16px; width: 40%; border-radius: 6px; }
  .l2 { height: 24px; width: 130px; border-radius: 99px; }
  .l3 { height: 12px; width: 60%; border-radius: 6px; }
  .more { display: flex; justify-content: center; margin-top: 16px; }
</style>
