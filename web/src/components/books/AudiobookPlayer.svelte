<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import CaretUp from "phosphor-svelte/lib/CaretUp";
  import ListBullets from "phosphor-svelte/lib/ListBullets";
  import Moon from "phosphor-svelte/lib/Moon";
  import Pause from "phosphor-svelte/lib/Pause";
  import Play from "phosphor-svelte/lib/Play";
  import SkipBack from "phosphor-svelte/lib/SkipBack";
  import SkipForward from "phosphor-svelte/lib/SkipForward";
  import X from "phosphor-svelte/lib/X";
  import { timecode } from "$format";
  import { skipLabel, skipRun, SKIP_RUN_MS } from "$player";
  import { CHAPTERS_STEPPER, chaptersLabel, countdownLabel, durationLabel, parseDuration, parseSpeed, SLEEP_FINE_STEPPER, SLEEP_PRESETS, SPEED_PRESETS, SPEED_STEPPER, speedLabel, timeLeftLabel } from "$listening";
  import { audiobook, chapterStep, currentChapter, extendSleep, pause, seek, setRate, setSleep, skip, stop, toggle } from "$lib/audiobook.svelte.js";
  import { ambientColor } from "$lib/images.js";
  import { modal } from "$lib/modal.js";
  import { player } from "$lib/playback.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import Artwork from "$components/Artwork.svelte";
  import SkipIcon from "$components/SkipIcon.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import StepSelector from "$components/StepSelector.svelte";
  import ChapterList from "./ChapterList.svelte";

  let book = $derived(audiobook.current);
  // `currentChapter` reads the position and chapters itself, so this follows both.
  let chapter = $derived(book ? currentChapter() : null);
  let chapterLength = $derived(chapter ? Math.max(1, chapter.end - chapter.start) : 1);
  let intoChapter = $derived(chapter ? Math.max(0, audiobook.positionMs - chapter.start) : 0);
  let bookFraction = $derived(book?.totalMs ? Math.min(1, audiobook.positionMs / book.totalMs) : 0);

  // A video starting pauses the book: the two never play over each other. Only
  // the video's arrival counts, as a book resumed while the video is still
  // fading out closes it (`resume`) and must not be paused by it.
  $effect(() => { if (player.current) untrack(() => { if (audiobook.playing) pause(); }); });

  // ---- the scrubber, over the chapter --------------------------------------------
  let dragging = $state(null);
  let shownInto = $derived(dragging ?? intoChapter);
  function scrub(event) { dragging = Number(event.currentTarget.value); }
  function release(event) {
    seek(chapter.start + Number(event.currentTarget.value));
    dragging = null;
  }

  // ---- skips and their bubble -------------------------------------------------------
  let run = $state(null);
  let runTimer;
  function jump(seconds) {
    skip(seconds);
    run = skipRun(run, seconds, Date.now());
    clearTimeout(runTimer);
    runTimer = setTimeout(() => (run = null), SKIP_RUN_MS);
  }

  // ---- speed and sleep panels ---------------------------------------------------------
  let panel = $state(null);
  const togglePanel = (name) => (panel = panel === name ? null : name);
  // What the viewer is lining up: a length of their own, or a number of chapters.
  let customMinutes = $state(45);
  let chapterCount = $state(1);
  let now = $state(Date.now());
  $effect(() => {
    if (audiobook.sleep?.kind !== "minutes") return;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 250);
    return () => clearInterval(timer);
  });
  let sleepLeft = $derived.by(() => {
    const sleep = audiobook.sleep;
    if (!sleep) return "";
    if (sleep.kind === "minutes") return countdownLabel(sleep.endsAt - now);
    return chaptersLabel(sleep.until - Math.max(0, chapter?.index ?? 0));
  });
  function startSleep(choice) { setSleep(choice); }

  // ---- the expanded view ----------------------------------------------------------------
  let showChapters = $state(false);
  let tint = $state(null);
  $effect(() => {
    const cover = book?.cover;
    tint = null;
    if (!cover) return;
    let stale = false;
    ambientColor(cover).then((color) => { if (!stale) tint = color; });
    return () => { stale = true; };
  });
  function collapse() { audiobook.expanded = false; panel = null; }

  function keys(event) {
    if (!book || !audiobook.expanded || event.defaultPrevented) return;
    // A panel's own slider steps the speed or the timer, not the book.
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(event.target?.tagName ?? "") && (event.target.type !== "range" || !!event.target.closest(".panel"));
    if (typing || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.key === "Escape") collapse();
    else if (event.key === " " || event.key === "k") toggle();
    else if (event.key === "ArrowLeft" || event.key === "j") jump(-15);
    else if (event.key === "ArrowRight" || event.key === "l") jump(30);
    else if (event.key === "[" || event.key === "<") setRate(audiobook.rate - 0.05);
    else if (event.key === "]" || event.key === ">") setRate(audiobook.rate + 0.05);
    else if (event.key === "p") chapterStep(-1);
    else if (event.key === "n") chapterStep(1);
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={keys} />

{#if book}
  <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
  <div class="bar" class:hidden={audiobook.expanded} transition:fly={{ y: 80, duration: motionMs(360), easing: expoOut }} aria-label="Now playing: {book.work.title}" role="region">
    <span class="line" aria-hidden="true"><span style:width="{bookFraction * 100}%"></span></span>
    <button class="who" onclick={() => (audiobook.expanded = true)} aria-label="Open the player">
      <span class="thumb">{#if book.cover}<img src={book.cover} alt="" />{:else}<Artwork work={book.work} kind="poster" width={48} rounded={false} />{/if}</span>
      <span class="what"><strong>{book.work.title}</strong><small>{chapter?.title || book.authors}</small></span>
    </button>
    <div class="mini-controls">
      <button class="icon-btn seek" aria-label="Back 15 seconds" onclick={() => jump(-15)}><SkipIcon back seconds={15} size={28} /></button>
      <button class="playpause" aria-label={audiobook.playing ? "Pause" : "Play"} onclick={toggle}>
        {#if audiobook.waiting && audiobook.playing}<span class="spinner sm"></span>{:else if audiobook.playing}<Pause size={20} weight="fill" />{:else}<Play size={20} weight="fill" />{/if}
      </button>
      <button class="icon-btn seek" aria-label="Forward 30 seconds" onclick={() => jump(30)}><SkipIcon seconds={30} size={28} /></button>
    </div>
    <div class="mini-side">
      {#if audiobook.rate !== 1}<Chip label={speedLabel(audiobook.rate)} />{/if}
      {#if audiobook.sleep}<Chip label={sleepLeft} icon={Moon} />{/if}
      <button class="icon-btn" aria-label="Open the player" onclick={() => (audiobook.expanded = true)}><CaretUp size={18} /></button>
      <button class="icon-btn" aria-label="Stop and close" onclick={stop}><X size={18} /></button>
    </div>
  </div>

  {#if audiobook.expanded}
    <div class="full" role="dialog" aria-modal="true" aria-label="{book.work.title}, playing" use:modal transition:fly={{ y: 60, duration: motionMs(420), easing: expoOut }} style:--tint={tint ?? undefined}>
      <div class="glow" aria-hidden="true">{#if book.cover}<img src={book.cover} alt="" />{/if}</div>
      <header>
        <button class="icon-btn" aria-label="Minimize" onclick={collapse}><CaretDown size={22} /></button>
        <span class="eyebrow">Listening</span>
        <button class="icon-btn" aria-label="Stop and close" onclick={stop}><X size={20} /></button>
      </header>

      <div class="stage" class:with-chapters={showChapters}>
        <div class="now" class:tight={!!panel}>
          <div class="art" class:playing={audiobook.playing}>{#if book.cover}<img src={book.cover} alt="Cover of {book.work.title}" />{:else}<Artwork work={book.work} kind="poster" width={400} rounded={false} />{/if}</div>
          <div class="titles">
            <p class="chapter-title">{chapter?.title || " "}</p>
            <h2><a href="/works/{book.work.id}" onclick={collapse}>{book.work.title}</a></h2>
            <p class="people">{book.authors}{#if book.narrators}<span>{" · "}Read by {book.narrators}</span>{/if}</p>
          </div>

          <div class="scrub">
            <div class="track" style:--p={shownInto / chapterLength}>
              {#if run}<span class="bubble" transition:fade={{ duration: motionMs(160) }}>{skipLabel(run.total)}</span>{/if}
              <input type="range" min="0" max={chapterLength} step="1000" value={shownInto} oninput={scrub} onchange={release} aria-label="Position in chapter" aria-valuetext="{timecode(shownInto)} of {timecode(chapterLength)}" />
            </div>
            <div class="times tabular"><span>{timecode(shownInto)}</span><span class="mid">{#if book.chapters.length}Chapter {Math.max(1, (chapter?.index ?? 0) + 1)} of {book.chapters.length}{/if}</span><span>−{timecode(chapterLength - shownInto)}</span></div>
            <p class="book-left">{timeLeftLabel(book.totalMs - audiobook.positionMs, audiobook.rate)}</p>
          </div>

          <div class="transport">
            <button class="icon-btn lg" aria-label="Previous chapter" onclick={() => chapterStep(-1)}><SkipBack size={24} weight="fill" /></button>
            <button class="icon-btn lg" aria-label="Back 15 seconds" onclick={() => jump(-15)}><SkipIcon back seconds={15} size={32} /></button>
            <button class="playpause big" aria-label={audiobook.playing ? "Pause" : "Play"} onclick={toggle}>
              {#if audiobook.waiting && audiobook.playing}<span class="spinner"></span>{:else if audiobook.playing}<Pause size={30} weight="fill" />{:else}<Play size={30} weight="fill" />{/if}
            </button>
            <button class="icon-btn lg" aria-label="Forward 30 seconds" onclick={() => jump(30)}><SkipIcon seconds={30} size={32} /></button>
            <button class="icon-btn lg" aria-label="Next chapter" onclick={() => chapterStep(1)}><SkipForward size={24} weight="fill" /></button>
          </div>

          <div class="tools">
            <button class="tool" class:on={panel === "speed" || audiobook.rate !== 1} aria-expanded={panel === "speed"} onclick={() => togglePanel("speed")}><span class="rate">{speedLabel(audiobook.rate)}</span>Speed</button>
            <button class="tool" class:on={panel === "sleep" || !!audiobook.sleep} aria-expanded={panel === "sleep"} onclick={() => togglePanel("sleep")}><Moon size={18} weight={audiobook.sleep ? "fill" : "regular"} /><span class:rate={audiobook.sleep?.kind === "minutes"}>{audiobook.sleep ? sleepLeft : "Sleep"}</span></button>
            {#if book.chapters.length}<button class="tool" class:on={showChapters} aria-pressed={showChapters} onclick={() => (showChapters = !showChapters)}><ListBullets size={18} />Chapters</button>{/if}
          </div>

          {#if panel === "speed"}
            <div class="panel" transition:fly={{ y: 8, duration: motionMs(220), easing: expoOut }}>
              <StepSelector value={audiobook.rate} stepper={SPEED_STEPPER} format={speedLabel} onchange={setRate} label="Playback speed" presets={SPEED_PRESETS} reset={1} parse={parseSpeed} />
            </div>
          {:else if panel === "sleep"}
            <div class="panel" transition:fly={{ y: 8, duration: motionMs(220), easing: expoOut }}>
              {#if audiobook.sleep}
                <div class="running">
                  <span class="countdown tabular" aria-live="off">{sleepLeft}</span>
                  <span class="running-note">{audiobook.sleep.kind === "minutes" ? "until the book pauses" : "then the book pauses"}</span>
                  <div class="running-actions">
                    <button type="button" class="btn sm" onclick={extendSleep}>{audiobook.sleep.kind === "minutes" ? "+5 min" : "+1 chapter"}</button>
                    <button type="button" class="btn sm" onclick={() => setSleep(null)}>Cancel</button>
                  </div>
                </div>
              {/if}
              <StepSelector value={customMinutes} stepper={SLEEP_FINE_STEPPER} format={durationLabel} onchange={(minutes) => (customMinutes = minutes)} label="Sleep timer length" presets={SLEEP_PRESETS} presetLabel={durationLabel} onpick={(minutes) => startSleep({ minutes })} selected={audiobook.sleep?.kind === "minutes" ? audiobook.sleep.minutes : null} parse={parseDuration} hint="Up to 12 h. Type 1:30 or 90, or scroll over it." />
              <button type="button" class="btn primary sm start" onclick={() => startSleep({ minutes: customMinutes })}>Pause in {durationLabel(customMinutes)}</button>
              {#if book.chapters.length}
                <div class="chapter-row">
                  <span class="chapter-lead">End of</span>
                  <StepSelector compact value={chapterCount} stepper={CHAPTERS_STEPPER} format={(count) => (count === 1 ? "this chapter" : `${count} chapters`)} onchange={(count) => (chapterCount = count)} label="Chapters to play" />
                  <button type="button" class="btn sm" onclick={() => startSleep({ chapters: chapterCount })}>Set</button>
                </div>
              {/if}
            </div>
          {/if}
        </div>

        {#if showChapters}
          <aside class="chapters" transition:fly={{ x: 40, duration: motionMs(320), easing: expoOut }} aria-label="Chapters">
            <ChapterList chapters={book.chapters} total={book.totalMs} current={audiobook.positionMs} onpick={seek} compact />
          </aside>
        {/if}
      </div>
    </div>
  {/if}
{/if}

<style>
  .bar { position: fixed; z-index: 45; left: calc(var(--nav-w) + 12px); right: 12px; bottom: 12px; display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); align-items: center; gap: 12px; padding: 10px 12px; border-radius: var(--r-l); background: rgb(14 16 20 / 0.86); backdrop-filter: blur(24px) saturate(1.4); border: 1px solid var(--line); box-shadow: var(--shadow-3); overflow: hidden; transition: left var(--nav-t) var(--ease-out), opacity var(--t), transform var(--t) var(--ease-out); }
  .bar.hidden { opacity: 0; pointer-events: none; transform: translateY(16px); }
  .line { position: absolute; left: 0; right: 0; top: 0; height: 2px; background: rgb(255 255 255 / 0.08); }
  .line span { display: block; height: 100%; background: var(--accent); transition: width 900ms linear; }
  .who { display: flex; align-items: center; gap: 12px; min-width: 0; text-align: left; border-radius: var(--r); }
  .who:active { transform: scale(var(--press)); }
  .thumb { flex: none; width: 48px; height: 48px; border-radius: var(--r-s); overflow: hidden; background: var(--surface-2); box-shadow: var(--shadow-1); }
  .thumb img, .art img, .glow img { width: 100%; height: 100%; object-fit: cover; display: block; }
  /* Without a cover, the placeholder art fills the square the cover would. */
  .thumb :global(.art), .art :global(.art) { width: 100%; height: 100%; aspect-ratio: auto; }
  .what { display: grid; min-width: 0; }
  .what strong { font-size: 0.92rem; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mini-controls { display: flex; align-items: center; gap: 6px; }
  .seek { width: 40px; height: 40px; }
  .playpause { display: grid; place-items: center; width: 44px; height: 44px; border-radius: 50%; background: var(--text); color: #0b0c0f; transition: transform var(--t-release) var(--ease-spring), background var(--t); }
  .playpause:hover { background: var(--accent); }
  .playpause:active { transform: scale(var(--press-small)); transition-duration: var(--t-press); }
  .playpause.big { width: 76px; height: 76px; }
  .mini-side { display: flex; align-items: center; justify-content: flex-end; gap: 4px; }

  .full { position: fixed; inset: 0; z-index: 90; display: grid; grid-template-rows: auto minmax(0, 1fr); background: var(--bg); overflow: hidden; }
  .glow { position: absolute; inset: -10%; z-index: 0; opacity: 0.5; filter: blur(80px) saturate(1.5); pointer-events: none; }
  .glow::after { content: ""; position: absolute; inset: 0; background: radial-gradient(70% 60% at 50% 30%, transparent, var(--bg) 85%); }
  .full > :not(.glow) { position: relative; z-index: 1; }
  header { display: flex; align-items: center; justify-content: space-between; padding: max(14px, env(safe-area-inset-top)) 18px 6px; }
  .stage { display: grid; grid-template-columns: minmax(0, 1fr); justify-items: center; overflow-y: auto; padding: 8px 20px 32px; }
  .stage.with-chapters { grid-template-columns: minmax(0, 1fr) minmax(280px, 380px); gap: 24px; align-items: start; }
  .now { display: grid; justify-items: center; gap: 22px; width: min(100%, 520px); padding-top: clamp(4px, 3vh, 40px); }
  .art { width: min(100%, 44vh, 400px); aspect-ratio: 1; border-radius: var(--r-l); overflow: hidden; background: var(--surface-2); box-shadow: 0 50px 100px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.08); transform: scale(0.94); transition: transform 700ms var(--ease-spring), width var(--t) var(--ease-out); }
  .art.playing { transform: none; }
  /* A speed or sleep panel open makes room by shrinking the cover, so it shows without scrolling. */
  .tight .art { width: min(100%, 26vh, 260px); }
  .titles { display: grid; justify-items: center; gap: 4px; text-align: center; max-width: 100%; }
  .chapter-title { color: var(--accent); font-weight: 650; font-size: 0.92rem; min-height: 1.4em; }
  h2 { font-size: clamp(1.3rem, 2.6vw, 1.8rem); font-weight: 750; letter-spacing: -0.03em; line-height: 1.15; text-wrap: balance; }
  h2 a:hover { text-decoration: underline; text-underline-offset: 4px; text-decoration-color: var(--text-3); }
  .people { color: var(--text-2); font-size: 0.92rem; }
  .people span { color: var(--text-3); }
  .scrub { display: grid; gap: 6px; width: 100%; }
  .track { position: relative; }
  .bubble { position: absolute; bottom: calc(100% + 6px); left: clamp(24px, calc(var(--p) * 100%), calc(100% - 24px)); transform: translateX(-50%); padding: 3px 10px; border-radius: 99px; background: var(--text); color: #0b0c0f; font-size: 0.8rem; font-weight: 700; font-variant-numeric: tabular-nums; pointer-events: none; animation: bubble-in var(--t) var(--ease-spring); }
  @keyframes bubble-in { from { transform: translateX(-50%) scale(0.4); } }
  input[type="range"] { width: 100%; height: 22px; accent-color: var(--accent); cursor: pointer; background: transparent; }
  .times { display: flex; justify-content: space-between; gap: 10px; color: var(--text-3); font-size: 0.8rem; }
  .times .mid { color: var(--text-2); }
  .book-left { text-align: center; color: var(--text-3); font-size: 0.82rem; }
  .transport { display: flex; align-items: center; justify-content: center; gap: clamp(6px, 2vw, 18px); }
  .icon-btn.lg { width: 56px; height: 56px; }
  .tools { display: flex; gap: 8px; flex-wrap: wrap; justify-content: center; }
  .tool { display: inline-flex; align-items: center; gap: 7px; height: 38px; padding: 0 14px; border-radius: 99px; background: var(--surface-2); color: var(--text-2); font-size: 0.86rem; font-weight: 600; transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  .tool:hover { background: var(--surface-3); color: var(--text); }
  .tool:active { transform: scale(var(--press)); }
  .tool.on { color: var(--accent); background: var(--accent-soft); }
  .rate { font-variant-numeric: tabular-nums; font-weight: 750; }
  .panel { display: grid; gap: 12px; width: 100%; padding: 14px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); }
  .running { display: grid; justify-items: center; gap: 2px; padding-bottom: 12px; border-bottom: 1px solid var(--line); }
  .countdown { font-size: 2.4rem; font-weight: 750; letter-spacing: -0.03em; line-height: 1.1; color: var(--accent); }
  .running-note { color: var(--text-3); font-size: 0.82rem; }
  .running-actions { display: flex; gap: 8px; margin-top: 8px; }
  .start { justify-self: center; }
  .chapter-lead { color: var(--text-2); font-size: 0.9rem; }
  .chapter-row { display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 10px; padding-top: 12px; border-top: 1px solid var(--line); }
  .chapters { width: 100%; max-height: calc(100dvh - 120px); overflow-y: auto; padding: 8px; border-radius: var(--r-l); background: rgb(255 255 255 / 0.03); border: 1px solid var(--line); scrollbar-width: thin; }

  @media (max-width: 759px) {
    .bar { left: 8px; right: 8px; bottom: calc(72px + env(safe-area-inset-bottom)); grid-template-columns: minmax(0, 1fr) auto; padding: 8px; }
    .mini-controls .seek { display: none; }
    .mini-side { display: none; }
    .stage.with-chapters { grid-template-columns: minmax(0, 1fr); }
    .stage.with-chapters .now { display: none; }
    .chapters { max-height: none; }
  }
</style>
