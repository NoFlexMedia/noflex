<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Now playing (DESIGN.md Music): the art large over its blurred, tinted copy;
     title, artist and album; the scrubber; shuffle, previous, play, next and
     repeat; then Lyrics, Queue and Devices, and the output line. A wide window
     puts the open panel beside the art; a narrow one puts it over the art.
     Changing tracks crossfades the art and words. -->
<script>
  import { untrack } from "svelte";
  import { fade, fly } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import Keyboard from "phosphor-svelte/lib/Keyboard";
  import Devices from "phosphor-svelte/lib/Devices";
  import Microphone from "phosphor-svelte/lib/MicrophoneStage";
  import Moon from "phosphor-svelte/lib/Moon";
  import Queue from "phosphor-svelte/lib/Queue";
  import Repeat from "phosphor-svelte/lib/Repeat";
  import RepeatOnce from "phosphor-svelte/lib/RepeatOnce";
  import Shuffle from "phosphor-svelte/lib/Shuffle";
  import SpeakerHigh from "phosphor-svelte/lib/SpeakerHigh";
  import SpeakerX from "phosphor-svelte/lib/SpeakerX";
  import Waveform from "phosphor-svelte/lib/Waveform";
  import X from "phosphor-svelte/lib/X";
  import { CachePolicy, TrackLyricsStore } from "$houdini";
  import { timecode } from "$format";
  import { request } from "$lib/graphql.js";
  import { countdownLabel } from "$listening";
  import { MUSIC_SLEEP_MINUTES, sleepChoiceLabel } from "$music/sleep";
  import { ambientColor, sized } from "$lib/images.js";
  import { modal } from "$lib/modal.js";
  import { albumTitle, coverOf } from "$lib/music/covers.svelte.js";
  import { cycleRepeat, music, next, pause, previous, seek, setShuffle, setSleep, setVolume, stopMusic, toggle } from "$lib/music/player.svelte.js";
  import { player } from "$lib/playback.svelte.js";
  import { motionMs } from "$lib/ui.svelte.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import { setHidden } from "$lib/music/actions.js";
  import { canKeep } from "$lib/music/offline/actions.svelte.js";
  import { stationInput } from "$lib/music/offline/plan.js";
  import { offline, STATION_HOURS } from "$lib/music/offline/offline.svelte.js";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import Heart from "$components/music/Heart.svelte";
  import ShortcutsDialog from "$components/ShortcutsDialog.svelte";
  import { shortcutsHelp } from "$lib/shortcuts.svelte.js";
  import Art from "./Art.svelte";
  import TransportButton from "./TransportButton.svelte";
  import WaveformBar from "./WaveformBar.svelte";
  import DevicesPanel from "./DevicesPanel.svelte";
  import LyricsPanel from "./LyricsPanel.svelte";
  import QueuePanel from "./QueuePanel.svelte";
  import SimilarPanel from "./SimilarPanel.svelte";

  let track = $derived(music.current?.track);

  /** The next cover settles in from slightly large as the last one fades under it. */
  function arrive(node, { duration }) {
    return { duration, easing: expoOut, css: (t) => `opacity: ${t}; transform: scale(${1.04 - 0.04 * t})` };
  }
  let artists = $derived((track?.musicTrack?.artists ?? []).filter((credit) => credit.role === "MAIN"));
  let featured = $derived((track?.musicTrack?.artists ?? []).filter((credit) => credit.role === "FEATURED"));
  let cover = $derived(coverOf(track));

  // A video starting pauses the music: the two never play over each other.
  $effect(() => { if (player.current) untrack(() => { if (music.playing && !music.remote) pause(); }); });

  // ---- the tint ------------------------------------------------------------------
  let tint = $state(null);
  $effect(() => {
    const url = cover;
    if (!url) { tint = null; return; }
    let stale = false;
    ambientColor(sized(url, 64)).then((color) => { if (!stale) tint = color; });
    return () => { stale = true; };
  });


  // ---- panels ------------------------------------------------------------------------
  let panel = $state(null);
  const togglePanel = (name) => (panel = panel === name ? null : name);
  // Lyrics are asked for whatever the track says (DESIGN.md Music): the first ask
  // for a track without lyrics of its own has the server look online, and it
  // shows Lyrics once some arrive. A miss is asked again the next time the track
  // plays, since a slow answer online is kept for then.
  let lyrics = $state(undefined);
  let lyricsFailed = $state(false);
  let lyricsFor = $derived(music.expanded ? track?.id ?? null : null);
  let knownToHave = $derived(!!track?.musicTrack?.hasLyrics);
  $effect(() => {
    const id = lyricsFor;
    lyrics = undefined;
    lyricsFailed = false;
    if (!id) return;
    let stale = false;
    const policy = untrack(() => knownToHave) ? CachePolicy.CacheOrNetwork : CachePolicy.NetworkOnly;
    request(new TrackLyricsStore(), { id }, { policy }).then(
      (data) => { if (!stale) lyrics = data.trackLyrics ?? null; },
      () => { if (!stale) { lyrics = null; lyricsFailed = true; } },
    );
    return () => { stale = true; };
  });
  let hasLyrics = $derived(knownToHave || !!lyrics?.lines?.length);
  $effect(() => { if (panel === "lyrics" && !hasLyrics) untrack(() => (panel = null)); });

  let muted = $state(null);
  function toggleMute() {
    if (muted != null) { setVolume(muted); muted = null; }
    else { muted = music.volume || 1; setVolume(0); }
  }

  function collapse() { music.expanded = false; }

  // ---- the sleep timer: its countdown moves each second while it runs ------------------------
  let now = $state(Date.now());
  $effect(() => {
    if (music.sleep?.kind !== "minutes") return;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });
  let sleepLeft = $derived(!music.sleep ? "" : music.sleep.kind === "minutes" ? countdownLabel(music.sleep.endsAt - now) : "End of track");

  // A station never ends, so it's kept as hours of it, made now (as Flutter keeps one).
  let station = $derived(music.queue?.radio && music.queue.id && !music.remote ? stationInput(music.queue.source) : null);
  let root = $state();
  function trackMenu(event) {
    if (!track) return;
    openWorkMenu({ work: track, heading: track.title, line: track.musicTrack?.artistCredit ?? "", key: null, card: null, anchor: event.currentTarget, returnTo: event.currentTarget, sheet: matchMedia("(pointer: coarse)").matches });
  }

  function keys(event) {
    if (!music.expanded || event.defaultPrevented) return;
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(event.target?.tagName ?? "") && event.target.type !== "range") return;
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
    if (event.key === "Escape") collapse();
    else if (event.key === " " || event.key === "k") toggle();
    else if (event.key === "ArrowLeft" || event.key === "j") seek(music.positionMs - 10_000);
    else if (event.key === "ArrowRight" || event.key === "l") seek(music.positionMs + 10_000);
    else if (event.key === "n") next();
    else if (event.key === "p") previous();
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={keys} />

{#if music.expanded && track}
  <div class="full" class:with-panel={!!panel} role="dialog" aria-modal="true" aria-label="Now playing: {track.title}" bind:this={root} use:modal transition:fly={{ y: 60, duration: motionMs(420), easing: expoOut }} style:--tint={tint ?? undefined}>
    <div class="glow" aria-hidden="true">
      {#key cover}{#if cover}<img src={sized(cover, 200)} alt="" transition:fade={{ duration: motionMs(600) }} />{/if}{/key}
    </div>
    <header>
      <button class="icon-btn" aria-label="Minimize" onclick={collapse}><CaretDown size={22} /></button>
      <p class="from"><span class="eyebrow">Playing from</span><strong>{music.queue?.title ?? ""}</strong></p>
      <span class="head-actions">
        <button class="icon-btn hide-touch" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)" onclick={() => (shortcutsHelp.open = true)}><Keyboard size={20} /></button>
        <a class="icon-btn" href="/account?tab=music" aria-label="Music settings" title="Music settings" onclick={collapse}><GearSix size={20} /></a>
        <button class="icon-btn" aria-label="More for {track.title}" onclick={trackMenu}><DotsThree size={22} weight="bold" /></button>
        <button class="icon-btn" aria-label="Stop and close" onclick={() => stopMusic()}><X size={20} /></button>
      </span>
    </header>

    <div class="stage">
      <div class="now">
        <div class="art" class:playing={music.playing} class:covered={!!panel}>
          {#key music.current?.itemId}<span class="layer" in:arrive={{ duration: motionMs(music.fading ? 900 : 420) }} out:fade={{ duration: motionMs(music.fading ? 900 : 420) }}><Art work={track} size={440} eager /></span>{/key}
        </div>

        <div class="titles">
          {#key music.current?.itemId}
            <div class="words" in:fade={{ duration: motionMs(music.fading ? 900 : 320) }}>
              <h2>{track.title}</h2>
              <p class="artist">
                {#each artists as credit, index (credit.artist.id)}{#if index}, {/if}<a href="/works/{credit.artist.id}" onclick={collapse}>{credit.artist.title}</a>{:else}{track.musicTrack?.artistCredit ?? ""}{/each}
                {#if featured.length}<span class="feat"> feat. {featured.map((credit) => credit.artist.title).join(", ")}</span>{/if}
              </p>
              {#if track.parentId}<a class="album" href="/works/{track.parentId}" onclick={collapse}>{albumTitle(track) ?? " "}</a>{/if}
            </div>
          {/key}
        </div>

        <div class="scrub">
          <WaveformBar />
          <div class="times tabular"><span>{timecode(music.positionMs)}</span><span>−{timecode(Math.max(0, music.durationMs - music.positionMs))}</span></div>
        </div>

        <div class="transport">
          <button class="icon-btn lg" aria-label="Shuffle" aria-pressed={!!music.queue?.shuffle} onclick={() => setShuffle(!music.queue?.shuffle)}><Shuffle size={22} /></button>
          <TransportButton kind="previous" size="lg" />
          <TransportButton kind="play" size="hero" />
          <TransportButton kind="next" size="lg" />
          <button class="icon-btn lg" aria-label={music.queue?.repeat === "ONE" ? "Repeat this track" : music.queue?.repeat === "ALL" ? "Repeat the queue" : "Repeat"} aria-pressed={music.queue?.repeat !== "OFF"} onclick={cycleRepeat}>
            {#if music.queue?.repeat === "ONE"}<RepeatOnce size={22} />{:else}<Repeat size={22} />{/if}
          </button>
        </div>

        {#if music.blocked}<p class="blocked">Press play to start: the browser holds sound back until this page is used.</p>{/if}

        <div class="tools">
          <Heart work={track} size={20} class="love" />
          {#if !offline.away}
            {@const hidden = !!music.current?.hidden}
            <button class="tool round" class:on={hidden} aria-pressed={hidden} aria-label={hidden ? "Play this again" : "Don’t play this"} title={hidden ? "Play this again" : "Don’t play this"} onclick={() => setHidden(track, !hidden)}><EyeSlash size={18} weight={hidden ? "fill" : "regular"} /></button>
          {/if}
          {#if hasLyrics}<button class="tool" class:on={panel === "lyrics"} aria-pressed={panel === "lyrics"} onclick={() => togglePanel("lyrics")}><Microphone size={18} />Lyrics</button>{/if}
          <button class="tool" class:on={panel === "queue"} aria-pressed={panel === "queue"} onclick={() => togglePanel("queue")}><Queue size={18} />Queue</button>
          <button class="tool" class:on={panel === "similar"} aria-pressed={panel === "similar"} onclick={() => togglePanel("similar")}><Waveform size={18} />Similar</button>
          <button class="tool" class:on={panel === "devices" || !!music.remote} aria-pressed={panel === "devices"} onclick={() => togglePanel("devices")}><Devices size={18} />Devices</button>
          {#if !music.remote}
            <Menu width={220} portal={root}>
              {#snippet trigger(props)}<button {...props} class="tool" class:on={!!music.sleep} aria-label={music.sleep ? `Sleep timer: ${sleepLeft}` : "Sleep timer"}><Moon size={18} weight={music.sleep ? "fill" : "regular"} /><span class:tabular={music.sleep?.kind === "minutes"}>{music.sleep ? sleepLeft : "Sleep"}</span></button>{/snippet}
              {#each MUSIC_SLEEP_MINUTES as minutes (minutes)}
                <MenuItem onSelect={() => setSleep({ minutes })} detail={music.sleep?.kind === "minutes" && music.sleep.minutes === minutes ? "Running" : null}>Pause in {sleepChoiceLabel(minutes)}</MenuItem>
              {/each}
              <MenuItem onSelect={() => setSleep("track")} detail={music.sleep?.kind === "track" ? "Running" : null}>Pause at the end of this track</MenuItem>
              {#if music.sleep}<MenuItem onSelect={() => setSleep(null)}>Turn off</MenuItem>{/if}
            </Menu>
          {/if}
          {#if station && canKeep()}
            <Menu width={220} portal={root}>
              {#snippet trigger(props)}<button {...props} class="tool"><DownloadSimple size={18} />Download</button>{/snippet}
              {#each STATION_HOURS as hours (hours)}
                <MenuItem onSelect={() => offline.keepStation(station, music.queue?.title ?? "Radio", hours)}>{hours === 1 ? "An hour" : `${hours} hours`} of this station</MenuItem>
              {/each}
            </Menu>
          {/if}
          <span class="volume">
            <button class="icon-btn sm" aria-label={music.volume ? "Mute" : "Unmute"} onclick={toggleMute}>{#if music.volume}<SpeakerHigh size={18} />{:else}<SpeakerX size={18} />{/if}</button>
            <input type="range" min="0" max="1" step="0.02" value={music.volume} oninput={(event) => { muted = null; setVolume(Number(event.currentTarget.value)); }} aria-label="Volume" />
          </span>
        </div>

        {#if music.output}<p class="output" aria-live="polite">{music.output}</p>{/if}
      </div>

      {#if panel}
        <aside class="pane" transition:fly={{ x: 40, duration: motionMs(320), easing: expoOut }} aria-label={panel === "queue" ? "Queue" : panel === "lyrics" ? "Lyrics" : panel === "similar" ? "Similar tracks" : "Devices"}>
          {#if panel === "queue"}<QueuePanel onclose={() => (panel = null)} portal={root} />
          {:else if panel === "lyrics"}<LyricsPanel onclose={() => (panel = null)} {lyrics} failed={lyricsFailed} />
          {:else if panel === "similar"}<SimilarPanel onclose={() => (panel = null)} />
          {:else}<DevicesPanel onclose={() => (panel = null)} />{/if}
        </aside>
      {/if}
    </div>
    <ShortcutsDialog portal={root} />
  </div>
{/if}

<style>
  .full { position: fixed; inset: 0; z-index: 90; display: grid; grid-template-rows: auto minmax(0, 1fr); background: var(--bg); overflow: hidden; }
  .glow { position: absolute; inset: -12%; z-index: 0; opacity: 0.55; filter: blur(90px) saturate(1.6); pointer-events: none; background-color: rgb(var(--tint, var(--ambient)) / 0.35); transition: background-color 1.2s var(--ease-out); }
  /* The art's colour washes up from the foot, following each new cover. */
  .full::before { content: ""; position: absolute; inset: 0; z-index: 0; pointer-events: none; background-color: rgb(var(--tint, var(--ambient)) / 0.16); mask-image: linear-gradient(to top, black, transparent 70%); transition: background-color 1.2s var(--ease-out); }
  .glow img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .glow::after { content: ""; position: absolute; inset: 0; background: radial-gradient(70% 60% at 50% 30%, transparent, var(--bg) 88%); }
  .full > :not(.glow) { position: relative; z-index: 1; }
  /* Equal sides, so "Playing from" sits in the middle whatever each side holds. */
  header { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2.4fr) minmax(0, 1fr); align-items: center; gap: 10px; padding: max(14px, env(safe-area-inset-top)) 18px 6px; }
  header > :first-child { justify-self: start; }
  .from { display: grid; justify-items: center; text-align: center; min-width: 0; }
  .from strong { font-size: 0.86rem; font-weight: 650; max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .head-actions { display: flex; justify-self: end; gap: 2px; }
  @media (hover: none) { .hide-touch { display: none; } }

  .stage { display: grid; grid-template-columns: minmax(0, 1fr); justify-items: center; overflow-y: auto; padding: 8px 20px 32px; }
  .with-panel .stage { grid-template-columns: minmax(0, 1fr) minmax(300px, 420px); gap: 28px; align-items: start; }
  .now { display: grid; justify-items: center; gap: clamp(12px, 2.2vh, 20px); width: min(100%, 500px); padding-top: clamp(4px, 2vh, 32px); }
  .art { position: relative; width: min(100%, 40vh, 440px); aspect-ratio: 1; border-radius: var(--r-l); overflow: hidden; background: var(--surface-2); box-shadow: 0 50px 100px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.08); transform: scale(0.94); transition: transform 700ms var(--ease-spring), width var(--t) var(--ease-out); }
  .art.playing { transform: none; }
  .layer { position: absolute; inset: 0; }
  .titles { display: grid; width: 100%; min-height: 5.2em; }
  .words { grid-area: 1 / 1; display: grid; justify-items: center; gap: 3px; text-align: center; min-width: 0; }
  h2 { font-size: clamp(1.3rem, 2.6vw, 1.8rem); font-weight: 750; letter-spacing: -0.03em; line-height: 1.15; text-wrap: balance; }
  .artist { color: var(--text-2); font-size: 0.98rem; }
  .artist a:hover, .album:hover { color: var(--text); text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
  .feat { color: var(--text-3); }
  .album { color: var(--text-3); font-size: 0.86rem; }

  .scrub { display: grid; gap: 4px; width: 100%; }
  input[type="range"] { width: 100%; height: 22px; accent-color: var(--accent); cursor: pointer; background: transparent; }
  .times { display: flex; justify-content: space-between; color: var(--text-3); font-size: 0.8rem; }
  .transport { display: flex; align-items: center; justify-content: center; gap: clamp(6px, 2vw, 16px); }
  .icon-btn.lg { width: 54px; height: 54px; }
  .blocked { color: var(--warning); font-size: 0.86rem; text-align: center; }
  .tools { display: flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 8px; }
  .tool { display: inline-flex; align-items: center; gap: 7px; height: 38px; padding: 0 14px; border-radius: 99px; background: var(--surface-2); color: var(--text-2); font-size: 0.86rem; font-weight: 600; transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  .tool:hover { background: var(--surface-3); color: var(--text); }
  .tool:active { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .tool.on { color: var(--accent); background: var(--accent-soft); }
  .tool.round { width: 38px; padding: 0; justify-content: center; }
  .volume { display: inline-flex; align-items: center; gap: 2px; }
  .volume input { width: 110px; }
  .output { color: var(--text-2); font-size: 0.8rem; text-align: center; text-wrap: balance; }

  .pane { width: 100%; max-height: calc(100dvh - 110px); display: grid; grid-template-rows: auto minmax(0, 1fr); border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); overflow: hidden; }

  /* A narrow window puts the panel over the art rather than beside it. */
  @media (max-width: 899px) {
    .with-panel .stage { grid-template-columns: minmax(0, 1fr); }
    .with-panel .now { display: none; }
    .pane { max-height: none; min-height: calc(100dvh - 110px); }
  }
</style>
