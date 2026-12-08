<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Check from "phosphor-svelte/lib/Check";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import { app } from "$lib/session.svelte.js";
  import { finish, STEPS } from "$lib/setup.svelte.js";

  /**
   * The end: what was looked at, what was left for later and where it waits,
   * and the scans still going. `done` records the guide finished and goes home.
   */
  let { scans, go, done } = $props();

  // Where each step's settings live afterwards.
  const LATER = { hardware: "acceleration", sources: "plugins", libraries: "libraries", smart: "indexing", photos: "photos", priorities: "resources", keys: "photos", requests: "requests", sharing: "users" };
  let steps = $derived(STEPS.filter((step) => step.key !== "hello" && step.key !== "done"));
  let skipped = $derived(steps.filter((step) => !app.setup.seen.includes(step.key)));

  let libraries = $derived(app.libraries);
  let running = $derived(scans.running.length);
  let found = $derived(libraries.reduce((sum, library) => sum + (scans.byLibrary[library.id]?.summary?.added ?? 0), 0));
</script>

<div class="done">
  <svg class="seal" viewBox="0 0 64 64" aria-hidden="true">
    <circle cx="32" cy="32" r="29" />
    <path d="M20 33 l8 8 l16 -18" />
  </svg>
  <p class="eyebrow">Setup complete</p>
  <h1>You’re all set.</h1>
  <p class="lead">
    {#if running}Scanning carries on in the background{found ? `: ${found} ${found === 1 ? "title" : "titles"} so far` : ""}. Titles appear on Home as they’re found, so you can start now.
    {:else if found}{found} {found === 1 ? "title is" : "titles are"} in and ready.
    {:else if libraries.length}Your libraries are set up. Titles appear on Home as the scans find them.
    {:else}Add a library whenever you’re ready, from Administration → Libraries.{/if}
  </p>

  <ul class="recap">
    {#each steps as step, index (step.key)}
      {@const seen = app.setup.seen.includes(step.key)}
      <li class:seen style:--i={index}>
        <span class="mark">{#if seen}<Check size={11} weight="bold" />{/if}</span>
        <span class="name">{step.label}</span>
        {#if !seen}
          {#if LATER[step.key]}<a class="later" href="/admin?tab={LATER[step.key]}">In Administration</a>{:else}<button class="later" onclick={() => go(step.key)}>Go back</button>{/if}
        {/if}
      </li>
    {/each}
  </ul>
  {#if skipped.length}<p class="s-sub">Anything skipped waits in Administration, and this guide stays there under Setup guide.</p>{/if}

  <div class="actions">
    <button class="btn primary lg" onclick={done}>Start watching<ArrowRight size={18} /></button>
    <a class="btn ghost lg" href="/admin" onclick={finish}><GearSix size={18} />Administration</a>
  </div>
</div>

<style>
  .done { display: grid; justify-items: start; gap: 16px; max-width: 760px; }
  .seal { width: 72px; height: 72px; margin-bottom: 4px; }
  .seal circle { fill: var(--accent-soft); stroke: var(--accent); stroke-width: 2.5; stroke-dasharray: 183; stroke-dashoffset: 183; animation: draw 900ms var(--ease-out) forwards 120ms; }
  .seal path { fill: none; stroke: var(--accent); stroke-width: 4.5; stroke-linecap: round; stroke-linejoin: round; stroke-dasharray: 40; stroke-dashoffset: 40; animation: draw 520ms var(--ease-out) forwards 760ms; }
  @keyframes draw { to { stroke-dashoffset: 0; } }
  h1 { font-size: clamp(2.3rem, 5vw, 4rem); font-weight: 720; letter-spacing: -0.05em; line-height: 1.02; }
  .lead { max-width: 600px; color: var(--text-2); font-size: 1.05rem; line-height: 1.6; }
  .done > :global(:not(svg)) { animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: 300ms; }
  .recap { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px 24px; width: 100%; margin: 12px 0 0; padding: 18px; border-radius: var(--r-l); border: 1px solid var(--line); background: rgb(7 8 11 / 0.7); backdrop-filter: blur(12px); list-style: none; }
  .recap li { display: flex; align-items: center; gap: 10px; padding: 6px 0; color: var(--text-3); font-size: 0.9rem; animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(420ms + var(--i) * 40ms); }
  .recap li.seen { color: var(--text-2); }
  .mark { display: grid; place-items: center; width: 20px; height: 20px; flex: none; border-radius: 50%; border: 1.5px solid var(--line-strong); color: var(--accent-ink); }
  .seen .mark { background: var(--accent); border-color: var(--accent); }
  .name { flex: 1; min-width: 0; }
  .later { color: var(--text-2); font-size: 0.8rem; font-weight: 600; text-decoration: underline; text-underline-offset: 3px; }
  .later:hover { color: var(--text); }
  .actions { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 8px; }
  @media (max-width: 640px) { .recap { grid-template-columns: 1fr; } }
  @media (prefers-reduced-motion: reduce) { .seal circle, .seal path { animation: none; stroke-dashoffset: 0; } .done > :global(*), .recap li { animation: none; } }
</style>
