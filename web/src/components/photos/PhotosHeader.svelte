<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import { page } from "$app/state";
  import { back as goBack, parentOf } from "$lib/photos/nav.js";
  import Menu from "$components/ui/Menu.svelte";
  import Tip from "$components/ui/Tip.svelte";

  /**
   * Every Photos page's header: an optional back button, a cover or avatar,
   * the title (or `heading`, for one edited in place), a subtitle line, the
   * page's actions, and `menu` (its `MenuItem`s) behind an overflow button.
   * `back` is `true` on a page under another, `"phone"` on one the sidebar
   * lists, which only a phone reaches through the Collections hub.
   * `subtitle` is text, or a snippet for one with markup of its own.
   * `details` sits under the subtitle (an album's description, say).
   */
  let { title = "", subtitle = null, back = false, cover = null, heading = null, details = null, actions = null, menu = null, menuLabel = "More" } = $props();

  let parent = $derived(parentOf(page.url.pathname));
</script>

<header class="page-head photos-head" class:has-back={!!back}>
  <div class="lead">
    {#if back}
      <span class="back" class:phone-only={back === "phone"}>
        <Tip text={`Back to ${parent.label}`} side="bottom">
          {#snippet children(props)}
            <button {...props} class="icon-btn" type="button" aria-label="Back to {parent.label}" onclick={() => goBack(page.url.pathname)}><ArrowLeft /></button>
          {/snippet}
        </Tip>
      </span>
    {/if}
    {#if cover}<span class="cover">{@render cover()}</span>{/if}
    <div class="titles">
      {#if heading}{@render heading()}{:else}<h1>{title}</h1>{/if}
      {#if typeof subtitle === "function"}<p>{@render subtitle()}</p>{:else if subtitle}<p>{subtitle}</p>{/if}
      {@render details?.()}
    </div>
  </div>
  {#if actions || menu}
    <div class="actions">
      {@render actions?.()}
      {#if menu}
        <Menu width={240}>
          {#snippet trigger(props)}<button {...props} class="icon-btn" type="button" aria-label={menuLabel}><DotsThreeVertical weight="bold" /></button>{/snippet}
          {@render menu()}
        </Menu>
      {/if}
    </div>
  {/if}
</header>

<style>
  .photos-head { align-items: center; }
  /* The title takes what the actions leave, and the actions wrap under it only when they leave too little. */
  .lead { display: flex; align-items: center; gap: 14px; flex: 1 1 0; min-width: min(100%, 240px); }
  .back { flex: none; margin-left: -8px; }
  /* Where the gutter holds it, the arrow hangs in it, so titles line up page to page with or without one. */
  @media (min-width: 1340px) { .back { margin: 0 -6px 0 -48px; } }
  .cover { display: grid; flex: none; }
  .titles { display: grid; min-width: 0; }
  .titles h1 { overflow-wrap: anywhere; }
  .titles :global(p) { margin-top: 4px; }
  @media (min-width: 760px) { .phone-only { display: none; } }
  @media (max-width: 759px) {
    .lead { gap: 10px; }
    .titles h1 { font-size: 1.7rem; }
  }
</style>
