<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Check from "phosphor-svelte/lib/Check";
  import List from "phosphor-svelte/lib/List";
  import SignOut from "phosphor-svelte/lib/SignOut";
  import X from "phosphor-svelte/lib/X";
  import { untrack } from "svelte";
  import { expoOut } from "svelte/easing";
  import { fade, fly } from "svelte/transition";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import { ScanWatch } from "$lib/scans.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { CHAPTERS, finish, markSeen, StepNav, STEPS, stepIndex } from "$lib/setup.svelte.js";
  import { motionMs, toast, toastClearance } from "$lib/ui.svelte.js";
  import BrandMark from "$components/BrandMark.svelte";
  import ArtWall from "$components/onboarding/ArtWall.svelte";
  import "$components/setup/setup.css";
  import AppsStep from "$components/setup/steps/AppsStep.svelte";
  import DoneStep from "$components/setup/steps/DoneStep.svelte";
  import HardwareStep from "$components/setup/steps/HardwareStep.svelte";
  import HelloStep from "$components/setup/steps/HelloStep.svelte";
  import KeysStep from "$components/setup/steps/KeysStep.svelte";
  import LibrariesStep from "$components/setup/steps/LibrariesStep.svelte";
  import PhotosStep from "$components/setup/steps/PhotosStep.svelte";
  import PrioritiesStep from "$components/setup/steps/PrioritiesStep.svelte";
  import RequestsStep from "$components/setup/steps/RequestsStep.svelte";
  import SharingStep from "$components/setup/steps/SharingStep.svelte";
  import SmartStep from "$components/setup/steps/SmartStep.svelte";
  import SourcesStep from "$components/setup/steps/SourcesStep.svelte";

  const VIEWS = { hello: HelloStep, hardware: HardwareStep, sources: SourcesStep, libraries: LibrariesStep, smart: SmartStep, photos: PhotosStep, priorities: PrioritiesStep, keys: KeysStep, requests: RequestsStep, sharing: SharingStep, apps: AppsStep, done: DoneStep };

  let { data } = $props();
  let admin = $derived(data.admin);

  $effect(() => { if (!app.viewer.isAdmin) goto("/", { replaceState: true }); });

  // Scans outlive the step that started them, so the guide follows them all.
  const scans = new ScanWatch((libraryId, scan) => {
    if (scan.state !== "FAILED") return;
    const name = app.libraries.find((library) => library.id === libraryId)?.name ?? "A library";
    toast(`Scan of ${name} failed: ${scan.error ?? "unknown error"}`, "error");
  });
  $effect(() => {
    const unread = app.libraries.filter((library) => !(library.id in untrack(() => scans.byLibrary)));
    for (const library of unread) scans.read(library.id);
  });
  let scanning = $derived(scans.running.length > 0);
  $effect(() => { if (scanning) return scans.follow(); });

  // A fresh server starts at the beginning; one coming back resumes where it left off.
  // Decided once: marking a step seen mustn't move a page that has no `?step=` yet.
  const landing = untrack(() => (app.setup.finished || !app.setup.seen.length ? "hello" : STEPS.find((step) => !app.setup.seen.includes(step.key))?.key ?? "done"));
  let step = $derived.by(() => {
    const asked = page.url.searchParams.get("step");
    return asked && stepIndex(asked) >= 0 ? asked : landing;
  });
  let index = $derived(stepIndex(step));
  let current = $derived(STEPS[index]);
  let View = $derived(VIEWS[step]);

  // Forward slides in from the right, back from the left.
  let direction = $state(1);
  let stage = $state();
  let railOpen = $state(false);

  const nav = new StepNav();
  // Before the next step mounts, however it was reached (Back in the browser too).
  $effect.pre(() => { step; untrack(() => nav.reset()); });

  function go(key, by = stepIndex(key) - index) {
    if (key === step) return;
    direction = by >= 0 ? 1 : -1;
    railOpen = false;
    goto(`?step=${key}`, { noScroll: true, keepFocus: false });
    stage?.scrollTo({ top: 0, behavior: "instant" });
  }

  async function next() {
    if (nav.action) {
      nav.busy = true;
      const stay = await nav.action().catch(() => true);
      nav.busy = false;
      if (stay === true) return;
    }
    forward();
  }
  const skip = forward;
  function forward() {
    const at = index;
    markSeen(step);
    if (at < STEPS.length - 1) go(STEPS[at + 1].key, 1);
  }
  const back = () => index > 0 && go(STEPS[index - 1].key, -1);

  function leave(to) {
    markSeen(step);
    goto(to);
  }
  function done() {
    finish();
    goto("/");
  }

  // Toasts rise above the footer, so one never lands on Back, Skip or Continue.
  function clearToasts(foot) {
    const observer = new ResizeObserver(() => (toastClearance.px = foot.offsetHeight));
    observer.observe(foot);
    return () => {
      observer.disconnect();
      toastClearance.px = 0;
    };
  }

  const chapterOf = (key) => STEPS.filter((each) => each.chapter === key);
  const seen = (key) => app.setup.seen.includes(key);
  let progress = $derived((index / (STEPS.length - 1)) * 100);
  let chapterLabel = $derived(CHAPTERS.find((chapter) => chapter.key === current?.chapter)?.label ?? "");
  let backdrop = $derived(step === "hello" || step === "done");
</script>

<svelte:head><title>{current?.label ?? "Setup"} · Set up NoFlex</title></svelte:head>

<main class="setup" id="main">
  {#if backdrop}<div class="wall" transition:fade={{ duration: motionMs(600) }}><ArtWall /></div>{/if}

  <nav class="rail" class:open={railOpen} aria-label="Setup steps">
    <div class="rail-head">
      <span class="brand"><BrandMark size={28} />NoFlex</span>
      <button class="icon-btn sm close" aria-label="Close steps" onclick={() => (railOpen = false)}><X size={16} /></button>
    </div>
    <ol class="chapters">
      {#each CHAPTERS as chapter (chapter.key)}
        <li>
          <p class="eyebrow">{chapter.label}</p>
          <ol class="steps">
            {#each chapterOf(chapter.key) as each (each.key)}
              {@const at = stepIndex(each.key)}
              <li class:now={each.key === step} class:done={seen(each.key) && each.key !== step} class:passed={at < index}>
                <button type="button" onclick={() => go(each.key)} aria-current={each.key === step ? "step" : undefined}>
                  <span class="mark">{#if seen(each.key) && each.key !== step}<Check size={11} weight="bold" />{/if}</span>
                  <span class="name">{each.label}</span>
                </button>
              </li>
            {/each}
          </ol>
        </li>
      {/each}
    </ol>
    <button class="leave" type="button" onclick={() => leave("/admin")}><SignOut size={15} />Finish later</button>
  </nav>
  {#if railOpen}<button class="scrim" aria-label="Close steps" onclick={() => (railOpen = false)} transition:fade={{ duration: motionMs(200) }}></button>{/if}

  <section class="main">
    <div class="meter" role="progressbar" aria-label="Setup progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(progress)}><span style:width="{progress}%"></span></div>
    <header class="top">
      <button class="icon-btn sm steps-btn" aria-label="Show steps" onclick={() => (railOpen = true)}><List size={18} /></button>
      <span class="where"><span class="chapter">{chapterLabel}</span><span class="count tabular">{index + 1} of {STEPS.length}</span></span>
      <span class="spacer"></span>
      {#if scanning}<span class="scan" role="status"><span class="spinner sm"></span>Scanning in the background</span>{/if}
    </header>

    <div class="stage" bind:this={stage}>
      <div class="slot">
        {#key step}
          <div class="view" in:fly={{ x: 48 * direction, duration: motionMs(560), easing: expoOut, opacity: 0 }} out:fly={{ x: -32 * direction, duration: motionMs(220), easing: expoOut, opacity: 0 }}>
            <View {admin} {scans} setNav={nav.claim()} {go} {done} />
          </div>
        {/key}
      </div>
    </div>

    {#if step !== "done"}
      <footer class="foot" {@attach clearToasts}>
        <button class="btn ghost" onclick={back} disabled={index === 0}><ArrowLeft size={16} />Back</button>
        <span class="spacer"></span>
        {#if nav.skip && index > 0}<button class="btn ghost" onclick={skip}>Skip for now</button>{/if}
        <button class="btn primary next" onclick={next} disabled={nav.disabled || nav.busy}>
          {#if nav.busy}<span class="spinner sm"></span>{/if}{nav.label}{#if !nav.busy}<ArrowRight size={16} />{/if}
        </button>
      </footer>
    {/if}
  </section>
</main>

<style>
  .setup { position: relative; display: grid; grid-template-columns: 280px minmax(0, 1fr); height: 100dvh; overflow: hidden; isolation: isolate; }
  .wall { position: absolute; inset: 0; z-index: -1; opacity: 0.55; pointer-events: none; }

  /* ---- the rail ---- */
  .rail { display: flex; flex-direction: column; gap: 28px; padding: 28px 18px 22px 26px; border-right: 1px solid var(--line); background: rgb(7 8 11 / 0.82); backdrop-filter: blur(20px); overflow-y: auto; z-index: 3; }
  .rail-head { display: flex; align-items: center; justify-content: space-between; }
  .brand { display: inline-flex; align-items: center; gap: 10px; font-size: 1.1rem; font-weight: 750; letter-spacing: -0.03em; }
  .close { display: none; }
  .chapters, .steps { display: grid; margin: 0; padding: 0; list-style: none; }
  .chapters { gap: 22px; flex: 1; align-content: start; }
  .chapters .eyebrow { margin-bottom: 8px; padding-left: 2px; }
  .steps { position: relative; }
  .steps li { position: relative; }
  /* The thread between marks, lit up to where the guide has reached. */
  .steps li:not(:last-child)::before { content: ""; position: absolute; left: 11px; top: 24px; bottom: -6px; width: 1.5px; background: var(--line-strong); transform-origin: top; }
  .steps li:not(:last-child)::after { content: ""; position: absolute; left: 11px; top: 24px; bottom: -6px; width: 1.5px; background: var(--accent); transform: scaleY(0); transform-origin: top; transition: transform var(--t-slow) var(--ease-out); }
  .steps li.passed:not(:last-child)::after { transform: scaleY(1); }
  .steps button { display: flex; align-items: center; gap: 12px; width: 100%; padding: 6px 8px 6px 0; border-radius: var(--r-s); color: var(--text-3); font-size: 0.9rem; font-weight: 550; text-align: left; transition: color var(--t) var(--ease-out); }
  .steps button:hover { color: var(--text-2); }
  .steps button:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .mark { position: relative; z-index: 1; display: grid; place-items: center; width: 24px; height: 24px; flex: none; border-radius: 50%; border: 1.5px solid var(--line-strong); background: var(--bg); color: var(--accent-ink); transition: background var(--t) var(--ease-out), border-color var(--t) var(--ease-out), transform var(--t-slow) var(--ease-spring); }
  .mark :global(svg) { animation: pop var(--t-slow) var(--ease-spring) both; }
  @keyframes pop { from { transform: scale(0); } }
  .done .mark { background: var(--accent); border-color: var(--accent); }
  .done button { color: var(--text-2); }
  .now button { color: var(--text); font-weight: 650; }
  .now .mark { border-color: var(--accent); transform: scale(1.08); box-shadow: 0 0 0 4px var(--accent-soft); }
  .now .mark::after { content: ""; width: 8px; height: 8px; border-radius: 50%; background: var(--accent); animation: pop var(--t-slow) var(--ease-spring) both; }
  .leave { display: inline-flex; align-items: center; gap: 8px; align-self: flex-start; padding: 6px 8px; margin-left: -8px; border-radius: var(--r-s); color: var(--text-3); font-size: 0.86rem; font-weight: 550; transition: color var(--t-fast), background var(--t-fast); }
  .leave:hover { color: var(--text); background: var(--surface-2); }

  /* ---- the page ---- */
  .main { position: relative; display: grid; grid-template-rows: auto auto minmax(0, 1fr) auto; min-width: 0; min-height: 0; }
  .meter { height: 2px; background: var(--line); }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t-slow) var(--ease-out); }
  .top { display: flex; align-items: center; gap: 12px; padding: 18px clamp(20px, 5vw, 72px) 0; min-height: 52px; }
  .steps-btn { display: none; }
  .where { display: flex; align-items: baseline; gap: 10px; font-size: 0.82rem; color: var(--text-3); }
  .chapter { color: var(--text-2); font-weight: 600; }
  .scan { display: inline-flex; align-items: center; gap: 8px; font-size: 0.82rem; color: var(--accent); animation: fade-up var(--t-slow) var(--ease-out) both; }
  .stage { overflow-y: auto; overflow-x: hidden; scrollbar-gutter: stable; }
  .slot { display: grid; padding: clamp(24px, 6vh, 64px) clamp(20px, 5vw, 72px) 48px; }
  /* Leaving and arriving steps share one cell, so neither shoves the other. */
  .view { grid-area: 1 / 1; min-width: 0; }
  .foot { display: flex; align-items: center; gap: 10px; padding: 14px clamp(20px, 5vw, 72px); border-top: 1px solid var(--line); background: rgb(7 8 11 / 0.86); backdrop-filter: blur(18px); }
  .next { min-width: 140px; }

  @media (max-width: 980px) {
    .setup { grid-template-columns: 1fr; }
    .rail { position: fixed; inset: 0 auto 0 0; width: min(320px, 86vw); transform: translateX(-102%); transition: transform var(--t-slow) var(--ease-out); box-shadow: var(--shadow-3); background: var(--bg-raised); }
    .rail.open { transform: none; }
    .close, .steps-btn { display: grid; }
    .scrim { position: fixed; inset: 0; z-index: 2; background: rgb(0 0 0 / 0.5); }
  }
  @media (max-width: 560px) {
    .foot { flex-wrap: wrap; }
    .foot .spacer { display: none; }
    .next { flex: 1; }
    .scan { display: none; }
  }
</style>
