<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { Timeline } from "$lib/photos/timeline.svelte.js";
  import State from "$components/State.svelte";
  import PhotosHeader from "./PhotosHeader.svelte";
  import ScopeView from "./ScopeView.svelte";

  /**
   * A page of photos in one scope: a heading, the timeline, and an empty
   * state. `kind` and `scope` as `ScopeView` and `Timeline` take them;
   * `empty` is `{ icon, title, message }`; `actions` sits beside the
   * heading. `timeline` is bindable, for a page acting on all of it.
   * Favorites is in the sidebar; the rest are under another page.
   */
  let { kind, scope, title, subtitle = null, empty, actions = null, ownerName = null, timeline = $bindable(null) } = $props();

  // A scope is fixed for a page; a new one is a new page.
  // svelte-ignore state_referenced_locally
  timeline = new Timeline(scope);
  let error = $state("");
  let loaded = $derived(timeline.loaded);
  let total = $derived(timeline.months.reduce((sum, month) => sum + month.count, 0));
  let back = $derived(kind === "favorites" ? "phone" : true);
  let line = $derived([subtitle, loaded ? `${total} ${total === 1 ? "item" : "items"}` : null].filter(Boolean).join(" · "));

  $effect(() => {
    timeline.refresh().catch((cause) => { error = cause.message; });
  });
</script>

{#snippet pageActions()}{@render actions(total)}{/snippet}

<div class="page">
  <PhotosHeader {title} subtitle={line || null} {back} actions={actions ? pageActions : null} />
  {#if error && !loaded}
    <State kind="error" title="This couldn’t load" message={error} action={() => { error = ""; timeline.refresh().catch((cause) => (error = cause.message)); }} />
  {:else if !loaded}
    <div class="skeleton grid" aria-busy="true"></div>
  {:else if !timeline.months.length}
    <State icon={empty.icon} title={empty.title} message={empty.message} />
  {:else}
    <ScopeView {timeline} {kind} {ownerName} />
  {/if}
</div>

<style>
  .skeleton.grid { height: 60vh; border-radius: 12px; }
</style>
