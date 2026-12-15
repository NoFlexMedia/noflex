<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Brain from "phosphor-svelte/lib/Brain";
  import Cpu from "phosphor-svelte/lib/Cpu";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import Memory from "phosphor-svelte/lib/Memory";
  import Play from "phosphor-svelte/lib/Play";
  import Stack from "phosphor-svelte/lib/Stack";
  import WifiHigh from "phosphor-svelte/lib/WifiHigh";
  import BackgroundPriority from "$components/admin/BackgroundPriority.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  /** What the server puts first when there's more to do than it can do at once. */
  let { go } = $props();

  const WORK = ["Scanning folders", "Fetching details", "Indexing for search", "Finding skip markers", "Studying photos", "Making optimized copies", "Plugins’ own tasks"];
</script>

<Step eyebrow="When there’s a lot to do" title="Priorities" lead="Everything you’ve set up so far is background work: nobody is waiting on it. Playing something, opening a page or uploading a photo always goes first. What you decide here is how patiently the rest waits its turn." wide>
  <BackgroundPriority />

  <div class="s-grid">
    <button type="button" class="link" onclick={() => go("sources")}>
      <span class="s-card"><div class="s-card-head"><span class="s-icon"><Stack size={19} /></span><div><h3>Which source wins</h3><small>For films, shows, music and books</small></div><ArrowRight size={16} /></div>
      <p>Decided on Where details come from.</p></span>
    </button>
    <button type="button" class="link" onclick={() => go("smart")}>
      <span class="s-card"><div class="s-card-head"><span class="s-icon"><Brain size={19} /></span><div><h3>Where models run</h3><small>Processor or graphics hardware</small></div><ArrowRight size={16} /></div>
      <p>Decided on Search and skipping.</p></span>
    </button>
  </div>

  <Learn title="How the server knows it’s busy">
    {#snippet figure()}
      <div class="signals">
        <span><Cpu size={16} />Processor</span>
        <span><Memory size={16} />Memory</span>
        <span><HardDrives size={16} />Disks</span>
        <span><WifiHigh size={16} />Network</span>
        <span class="play"><Play size={14} weight="fill" />Someone watching</span>
      </div>
    {/snippet}
    <p>Every couple of seconds the server reads how hard its processor, memory, disks and network are working. A brief spike changes nothing; a sustained load makes it <strong>busy</strong>, and a severe one, like memory running short, <strong>struggling</strong>.</p>
    <p>While someone is watching, it calls itself busy sooner, so a film never stutters because a scan picked that moment.</p>
    <p>Busy, background work waits; past the wait you choose, it does one piece and waits again, so it always finishes eventually. What waits: {WORK.join(", ").toLowerCase()}.</p>
  </Learn>
</Step>

<style>
  /* The button is what's hit and never moves, so a release near its edge still lands; its card lifts and sinks. */
  .link { display: grid; text-align: left; cursor: pointer; border-radius: var(--r-l); }
  .link > .s-card { height: 100%; transition: border-color var(--t), background var(--t), transform var(--t-release) var(--ease-spring); }
  .link:hover > .s-card { border-color: var(--line-strong); background: var(--surface-2); transform: translateY(var(--lift)); }
  .link:active > .s-card { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .link:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .link .s-card-head > :global(svg) { color: var(--text-3); transition: transform var(--t) var(--ease-out), color var(--t); }
  .link:hover .s-card-head > :global(svg) { transform: translateX(3px); color: var(--text); }
  .signals { display: flex; flex-wrap: wrap; gap: 8px; padding: 6px 0 2px; }
  .signals span { display: inline-flex; align-items: center; gap: 7px; padding: 7px 11px; border-radius: var(--r-s); background: var(--surface-2); color: var(--text-2); font-size: 0.8rem; font-weight: 550; }
  .signals .play { background: var(--accent-soft); color: var(--accent); }
</style>
