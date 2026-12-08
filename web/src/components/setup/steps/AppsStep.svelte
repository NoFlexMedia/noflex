<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import Browser from "phosphor-svelte/lib/Browser";
  import Check from "phosphor-svelte/lib/Check";
  import Copy from "phosphor-svelte/lib/Copy";
  import DesktopTower from "phosphor-svelte/lib/DesktopTower";
  import DeviceMobile from "phosphor-svelte/lib/DeviceMobile";
  import Screencast from "phosphor-svelte/lib/Screencast";
  import Television from "phosphor-svelte/lib/Television";
  import { graphql } from "$houdini";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import Step from "../Step.svelte";

  // Every way to watch, and signing a TV in from here while it's in front of them.

  const DOWNLOAD = "https://noflex.dev/download";
  const origin = typeof location === "undefined" ? "" : location.origin;
  let copied = $state(false);
  async function copy() {
    try { await navigator.clipboard.writeText(origin); copied = true; setTimeout(() => (copied = false), 1600); } catch { /* the address stays on screen */ }
  }

  const authorize = graphql(`
    mutation SetupLinkDevice($code: String!) { authorizeDeviceCode(code: $code) }
  `);
  let code = $state("");
  let linking = $state(false);
  let linked = $state(false);
  async function link(event) {
    event.preventDefault();
    linking = true;
    const result = await attempt(() => authorize.mutate({ code: code.trim() }));
    linking = false;
    if (!result) return;
    if (result.data.authorizeDeviceCode) { linked = true; code = ""; toast("Signed in on the TV", "success"); }
    else toast("That code didn’t match a screen waiting to sign in. Check it, or show a new one on the TV.", "error");
  }
</script>

<Step eyebrow="Watch anywhere" title="The apps" lead="This server is what you set up once. To watch, people open it in a browser or one of the apps, which sign in to it and remember it." wide>
  <div class="apps">
    <section class="s-card here">
      <div class="s-card-head"><span class="s-icon on"><Browser size={20} /></span><div><h3>Any browser</h3><small>You’re using it now</small></div></div>
      <p>Phones and computers alike. Share this address with the people you invite:</p>
      <div class="address">
        <code>{origin}</code>
        <button class="icon-btn sm" aria-label="Copy the address" onclick={copy}>{#if copied}<Check size={15} />{:else}<Copy size={15} />{/if}</button>
      </div>
    </section>

    <section class="s-card tv">
      <div class="s-card-head"><span class="s-icon on"><Television size={20} /></span><div><h3>Your TV</h3><small>Google TV, Android TV and LG webOS</small></div></div>
      <p>Open NoFlex on the TV and choose this server. It shows a short code: type it here and the TV signs in as you, no remote typing needed.</p>
      {#if linked}
        <p class="s-status ok"><Check size={15} weight="bold" />The TV is signed in. Link another the same way.</p>
      {/if}
      <form class="code" onsubmit={link}>
        <input class="input" bind:value={code} placeholder="Code on the TV" autocomplete="off" autocapitalize="characters" spellcheck="false" aria-label="Code shown on the TV" />
        <button class="btn" disabled={linking || code.trim().length < 4}>{#if linking}<span class="spinner sm"></span>{/if}Sign in the TV</button>
      </form>
      <small>Later, the same is in Account → Devices → Link a device.</small>
    </section>

    <section class="s-card">
      <div class="s-card-head"><span class="s-icon"><DeviceMobile size={20} /></span><div><h3>Phones and tablets</h3><small>Android and iOS</small></div></div>
      <p>Downloads to watch offline, photo backup from the camera roll, and picture-in-picture.</p>
      <a class="more" href={DOWNLOAD} target="_blank" rel="noopener noreferrer">Get the app<ArrowSquareOut size={14} /></a>
    </section>

    <section class="s-card">
      <div class="s-card-head"><span class="s-icon"><DesktopTower size={20} /></span><div><h3>Computers</h3><small>macOS, Windows and Linux</small></div></div>
      <p>The same app as on phones, for a bigger screen with a keyboard, and plays what browsers can’t.</p>
      <a class="more" href={DOWNLOAD} target="_blank" rel="noopener noreferrer">Get the app<ArrowSquareOut size={14} /></a>
    </section>

    <section class="s-card">
      <div class="s-card-head"><span class="s-icon"><Screencast size={20} /></span><div><h3>Cast and AirPlay</h3><small>From the browser or the apps</small></div></div>
      <p>Send what’s playing to a Chromecast or Google TV from its Play on button, and keep the phone as the remote.</p>
    </section>
  </div>
</Step>

<style>
  .apps { display: grid; grid-template-columns: repeat(6, minmax(0, 1fr)); gap: 12px; }
  .apps > :global(*) { grid-column: span 2; animation: fade-up var(--t-slow) var(--ease-out) both; }
  .apps > .here, .apps > .tv { grid-column: span 3; }
  .apps > :global(:nth-child(2)) { animation-delay: 60ms; }
  .apps > :global(:nth-child(3)) { animation-delay: 120ms; }
  .apps > :global(:nth-child(4)) { animation-delay: 160ms; }
  .apps > :global(:nth-child(5)) { animation-delay: 200ms; }
  .address { display: flex; align-items: center; gap: 8px; padding: 8px 8px 8px 12px; border-radius: var(--r); background: var(--bg); border: 1px solid var(--line); }
  .address code { flex: 1; min-width: 0; overflow-wrap: anywhere; color: var(--text); font-size: 0.9rem; }
  .code { display: flex; gap: 8px; }
  .code input { flex: 1; min-width: 0; }
  .code input:not(:placeholder-shown) { text-transform: uppercase; letter-spacing: 0.12em; font-weight: 600; }
  .more { display: inline-flex; align-items: center; gap: 6px; justify-self: start; color: var(--text); font-size: 0.88rem; font-weight: 600; transition: gap var(--t) var(--ease-out); }
  .more:hover { gap: 9px; }
  @media (max-width: 900px) { .apps > :global(*), .apps > .here, .apps > .tv { grid-column: span 6; } }
  @media (prefers-reduced-motion: reduce) { .apps > :global(*) { animation: none; } }
</style>
