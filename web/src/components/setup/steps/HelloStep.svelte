<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import Browser from "phosphor-svelte/lib/Browser";
  import Cpu from "phosphor-svelte/lib/Cpu";
  import DeviceMobile from "phosphor-svelte/lib/DeviceMobile";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import Plug from "phosphor-svelte/lib/Plug";
  import Television from "phosphor-svelte/lib/Television";
  import { app } from "$lib/session.svelte.js";
  import { STEPS } from "$lib/setup.svelte.js";
  import BrandMark from "$components/BrandMark.svelte";

  /** The guide's first page: what NoFlex is made of, and how long this takes. */
  let { setNav: claimed, go } = $props();
  // Kept from mount: read later, the prop would hand out the next step's setter.
  const setNav = untrack(() => claimed);
  // Someone coming back goes on from the first step they haven't seen.
  const resume = app.setup.finished ? null : STEPS.find((step) => step.key !== "hello" && !app.setup.seen.includes(step.key) && app.setup.seen.length);
  $effect(() => setNav({ label: resume ? "Pick up where you left off" : "Begin", skip: false, action: resume ? async () => { go(resume.key); return true; } : null }));

  const PARTS = [
    { icon: FolderOpen, title: "Your files", body: "Films, shows, music, books and photos stay in your folders, as they are." },
    { icon: Cpu, title: "This server", body: "Reads them, prepares video for each screen, and keeps everything private to you." },
    { icon: Plug, title: "Plugins", body: "Bring in posters, details and subtitles, and connect the services you already use." },
    { icon: Television, title: "Your screens", body: "A browser, phones, tablets and TVs, at home or away." },
  ];
</script>

<div class="hello">
  <div class="mark"><BrandMark size={64} intro /></div>
  <p class="eyebrow">Welcome, {app.viewer.name}</p>
  <h1>This server is yours.<br /><span>Let’s set it up together.</span></h1>
  <p class="lead">In about ten minutes you’ll decide what it does, how it behaves and who it’s for. Each step says what a choice means before you make it. Anything you skip waits in Administration, and every choice can be changed there later.</p>

  <figure class="diagram" aria-label="How NoFlex fits together">
    <div class="flow">
      <div class="flow-node"><FolderOpen size={20} /><strong>Files</strong></div>
      <span class="flow-link"></span>
      <div class="flow-node lit"><BrandMark size={20} /><strong>NoFlex</strong></div>
      <span class="flow-link" style:--d="0.6s"></span>
      <div class="flow-node screens"><span class="row-icons"><Browser size={18} /><DeviceMobile size={18} /><Television size={18} /></span><strong>Screens</strong></div>
    </div>
    <div class="plugins"><span class="flow-link up" style:--d="1.2s"></span><div class="flow-node"><Plug size={18} /><strong>Plugins</strong></div></div>
  </figure>

  <ul class="parts">
    {#each PARTS as part, index (part.title)}
      {@const Glyph = part.icon}
      <li style:--i={index}><span class="s-icon"><Glyph size={19} /></span><span><strong>{part.title}</strong><small>{part.body}</small></span></li>
    {/each}
  </ul>

  <button type="button" class="shortcut" onclick={() => go("libraries")}><FastForward size={15} />Just add my media for now</button>
</div>

<style>
  .hello { display: grid; gap: 18px; max-width: 820px; }
  .mark { width: 64px; height: 64px; margin-bottom: 8px; filter: drop-shadow(0 18px 40px rgb(212 255 90 / 0.18)); }
  h1 { font-size: clamp(2.3rem, 5vw, 4rem); font-weight: 720; letter-spacing: -0.05em; line-height: 1.02; }
  h1 span { color: var(--text-3); }
  .lead { max-width: 640px; color: var(--text-2); font-size: 1.05rem; line-height: 1.65; }
  .hello > :global(*) { animation: fade-up var(--t-slow) var(--ease-out) both; }
  .hello > :global(:nth-child(2)) { animation-delay: 140ms; }
  .hello > :global(:nth-child(3)) { animation-delay: 200ms; }
  .hello > :global(:nth-child(4)) { animation-delay: 280ms; }
  .hello > :global(:nth-child(5)) { animation-delay: 380ms; }
  .hello > :global(:nth-child(n + 6)) { animation-delay: 460ms; }
  .diagram { position: relative; margin: 10px 0 0; max-width: 560px; padding: 14px 16px 18px; border-radius: var(--r-l); border: 1px solid var(--line); background: rgb(7 8 11 / 0.6); backdrop-filter: blur(12px); }
  .diagram .flow { padding-top: 4px; overflow: visible; }
  .screens .row-icons { display: flex; gap: 4px; }
  /* Plugins feed the server from below, its line climbing into the middle box. */
  .plugins { display: grid; justify-items: center; margin-top: 0; }
  .plugins .up { width: 1.5px; height: 26px; min-width: 0; flex: none; }
  .plugins .up::after { animation-name: climb; left: -2.25px; }
  @keyframes climb { 0% { top: 100%; opacity: 0; } 15% { opacity: 1; } 85% { opacity: 1; } 100% { top: -6px; opacity: 0; } }
  .parts { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px 24px; margin: 10px 0 0; padding: 0; list-style: none; }
  .parts li { display: flex; gap: 12px; align-items: flex-start; animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(420ms + var(--i) * 60ms); }
  .parts span:last-child { display: grid; gap: 2px; }
  .parts strong { font-size: 0.94rem; font-weight: 600; }
  .parts small { color: var(--text-3); font-size: 0.84rem; line-height: 1.5; }
  .shortcut { display: inline-flex; align-items: center; gap: 8px; justify-self: start; margin-top: 6px; padding: 6px 10px; margin-left: -10px; border-radius: var(--r-s); color: var(--text-3); font-size: 0.86rem; font-weight: 550; transition: color var(--t-fast), background var(--t-fast); }
  .shortcut:hover { color: var(--text); background: var(--surface-2); }
  @media (max-width: 640px) { .parts { grid-template-columns: 1fr; } }
  @media (prefers-reduced-motion: reduce) { .hello > :global(*), .parts li { animation: none; } }
</style>
