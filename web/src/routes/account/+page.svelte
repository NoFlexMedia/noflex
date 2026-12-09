<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Avatar from "$components/Avatar.svelte";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { Tabs as BitsTabs } from "bits-ui";
  import { titleCase } from "$format";
  import { date } from "$lib/format.js";
  import { failure, refetch } from "$lib/graphql.js";
  import { reporting } from "$lib/reports.svelte.js";
  import { discovery } from "$lib/requests.svelte.js";
  import { app, logout } from "$lib/session.svelte.js";
  import State from "$components/State.svelte";
  import DevicesTab from "$components/account/DevicesTab.svelte";
  import DownloadsTab from "$components/account/DownloadsTab.svelte";
  import HistoryTab from "$components/account/HistoryTab.svelte";
  import IntegrationsTab from "$components/account/IntegrationsTab.svelte";
  import PhotosTab from "$components/account/PhotosTab.svelte";
  import ReportsTab from "$components/account/ReportsTab.svelte";
  import RequestsTab from "$components/account/RequestsTab.svelte";
  import ProfileTab from "$components/account/ProfileTab.svelte";
  import MusicTab from "$components/account/MusicTab.svelte";
  import ServersTab from "$components/account/ServersTab.svelte";
  import SmartTranscodingTab from "$components/account/SmartTranscodingTab.svelte";
  import SidebarEditor from "$components/SidebarEditor.svelte";
  import Tabs from "$components/ui/Tabs.svelte";

  // Photos is there for anyone with a library, who may make one, or whom others share with.
  let photos = $derived(!!(app.photos.libraryId || app.photos.canCreate || app.photos.shared));
  // Requests are there wherever Discover is, and for anyone who already made some.
  let requests = $derived(discovery.enabled || page.url.searchParams.get("tab") === "requests");
  // Reports are there for anyone who may report, and for a notification about one.
  let reports = $derived(reporting.allowed || page.url.searchParams.get("tab") === "reports");
  // Music's playback settings are there for anyone with music to play.
  let musicTab = $derived(app.categories.some((row) => row.category === "MUSIC") || page.url.searchParams.get("tab") === "music");
  let tabs = $derived(["profile", ...(requests ? ["requests"] : []), ...(reports ? ["reports"] : []), "devices", "smart", ...(musicTab ? ["music"] : []), ...(photos ? ["photos"] : []), "sidebar", "servers", "integrations", "downloads", "history"]);
  let tab = $derived(tabs.includes(page.url.searchParams.get("tab") ?? "") ? page.url.searchParams.get("tab") : "profile");

  let { data: route } = $props();
  let account = $derived(route.account);
  let data = $derived($account.data);
  let activeJobs = $derived((data?.exportJobs.edges ?? []).filter(({ node: job }) => ["QUEUED", "RUNNING", "CANCEL_REQUESTED"].includes(job.status)).length);
  let items = $derived([
    { value: "profile", label: "Profile" },
    ...(requests ? [{ value: "requests", label: "Requests" }] : []),
    ...(reports ? [{ value: "reports", label: "Reports" }] : []),
    { value: "devices", label: "Devices & keys", count: data ? data.mySessions.length : null },
    { value: "smart", label: "Smart transcoding" },
    ...(musicTab ? [{ value: "music", label: "Music" }] : []),
    ...(photos ? [{ value: "photos", label: "Photos" }] : []),
    { value: "sidebar", label: "Sidebar" },
    { value: "servers", label: "Servers" },
    { value: "integrations", label: "Integrations" },
    { value: "downloads", label: "Offline copies", count: activeJobs || null },
    { value: "history", label: "History" },
  ]);

  function setTab(next) {
    const params = new URLSearchParams(page.url.searchParams);
    if (next === "profile") params.delete("tab"); else params.set("tab", next);
    goto(`?${params}`, { replaceState: true, noScroll: true, keepFocus: true });
  }
</script>

<svelte:head><title>Account · NoFlex</title></svelte:head>

<div class="page">
  <header class="page-head">
    <div class="who">
      <Avatar user={app.viewer} size={72} />
      <div>
        <p class="eyebrow">Your account</p>
        <h1>{app.viewer.name}</h1>
        <p>{titleCase(app.viewer.role)} · Member since {date(app.viewer.createdAt, { month: "long", year: "numeric" })}</p>
      </div>
    </div>
    <div class="actions"><button class="btn ghost" onclick={logout}><SignOut size={16} />Sign out</button></div>
  </header>

  <Tabs value={tab} onchange={setTab} {items} label="Account sections">
    {#if failure($account) && !data && tab !== "history"}
      <div class="panel-body"><State kind="error" title="Your account didn’t load" message={failure($account)} action={() => refetch(account)} /></div>
    {:else}
      <BitsTabs.Content value="profile" class="panel-body"><ProfileTab {account} /></BitsTabs.Content>
      {#if requests}<BitsTabs.Content value="requests" class="panel-body">{#if tab === "requests"}<RequestsTab />{/if}</BitsTabs.Content>{/if}
      {#if reports}<BitsTabs.Content value="reports" class="panel-body">{#if tab === "reports"}<ReportsTab />{/if}</BitsTabs.Content>{/if}
      <BitsTabs.Content value="devices" class="panel-body"><DevicesTab {account} /></BitsTabs.Content>
      <BitsTabs.Content value="smart" class="panel-body"><SmartTranscodingTab /></BitsTabs.Content>
      {#if musicTab}<BitsTabs.Content value="music" class="panel-body"><MusicTab /></BitsTabs.Content>{/if}
      <!-- Read only while it shows: it asks after several things, and follows a conversion. -->
      {#if photos}<BitsTabs.Content value="photos" class="panel-body">{#if tab === "photos"}<PhotosTab />{/if}</BitsTabs.Content>{/if}
      <BitsTabs.Content value="sidebar" class="panel-body"><SidebarEditor /></BitsTabs.Content>
      <BitsTabs.Content value="servers" class="panel-body"><ServersTab /></BitsTabs.Content>
      <BitsTabs.Content value="integrations" class="panel-body"><IntegrationsTab {account} /></BitsTabs.Content>
      <BitsTabs.Content value="downloads" class="panel-body"><DownloadsTab {account} /></BitsTabs.Content>
    {/if}
    <BitsTabs.Content value="history" class="panel-body"><HistoryTab /></BitsTabs.Content>
  </Tabs>
</div>

<style>
  .who { display: flex; align-items: center; gap: 20px; }
  .who :global(.avatar) { box-shadow: 0 18px 40px -16px rgb(212 255 90 / 0.5); }
  .page :global(.panel-body) { margin-top: 28px; animation: fade-up 360ms var(--ease-out); outline: none; }
  @media (max-width: 520px) { .who { gap: 14px; } .who :global(.avatar) { width: 56px !important; height: 56px !important; font-size: 1.2rem !important; } }
</style>
