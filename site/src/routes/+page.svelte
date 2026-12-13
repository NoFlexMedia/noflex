<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import ArrowUpRight from "phosphor-svelte/lib/ArrowUpRight";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Broadcast from "phosphor-svelte/lib/Broadcast";
  import ChartLine from "phosphor-svelte/lib/ChartLine";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import FastForward from "phosphor-svelte/lib/FastForward";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import GitPullRequest from "phosphor-svelte/lib/GitPullRequest";
  import GithubLogo from "phosphor-svelte/lib/GithubLogo";
  import Key from "phosphor-svelte/lib/Key";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import PuzzlePiece from "phosphor-svelte/lib/PuzzlePiece";
  import QrCode from "phosphor-svelte/lib/QrCode";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import Snowflake from "phosphor-svelte/lib/Snowflake";
  import Subtitles from "phosphor-svelte/lib/Subtitles";
  import Sun from "phosphor-svelte/lib/Sun";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import { siFlutter, siGraphql, siNixos, siRust, siSvelte, siTurso, siWebassembly } from "simple-icons";
  import FeatureGrid from "$components/FeatureGrid.svelte";
  import Hero from "$components/Hero.svelte";
  import SimpleIcon from "$components/SimpleIcon.svelte";
  import Terminal from "$components/Terminal.svelte";
  import Timeline from "$components/photos/Timeline.svelte";
  import Adaptive from "$components/home/Adaptive.svelte";
  import Decision from "$components/home/Decision.svelte";
  import Devices from "$components/home/Devices.svelte";
  import Friends from "$components/home/Friends.svelte";
  import Gallery from "$components/home/Gallery.svelte";
  import Parser from "$components/home/Parser.svelte";
  import Plugins from "$components/home/Plugins.svelte";
  import ReadyQueue from "$components/home/ReadyQueue.svelte";
  import SmartSearch from "$components/home/SmartSearch.svelte";
  import { reveal, tilt } from "$lib/actions";
  import { backdrop, links, stills } from "$lib/site";

  const more = [
    { icon: Broadcast, title: "NoFlex Connect", text: "Start a movie on the TV and control playback from your phone. Google Cast and AirPlay from the browser are still in testing." },
    { icon: UsersThree, title: "Shared TVs", text: "Each person who signs in on the TV can lock their profile with a PIN. The server checks the PIN when you switch profiles." },
    { icon: QrCode, title: "TV sign-in", text: "Scan the QR code on the TV with your phone to sign in without typing a password on the remote." },
    { icon: Sun, title: "HDR playback", text: "For SDR screens, NoFlex can tone-map HDR10, HDR10+, HLG and Dolby Vision on the GPU." },
    { icon: Subtitles, title: "Subtitles and audio", text: "Switch languages without re-encoding the video when your device supports the track. NoFlex burns in image subtitles only when necessary." },
    { icon: FastForward, title: "Skip intros and credits", text: "Skip an intro with one tap or set it to skip automatically. If there’s a scene after the credits, Up Next waits for it." },
    { icon: FilmStrip, title: "Chapters and previews", text: "Jump to a chapter or drag the playhead to preview a scene." },
    { icon: DownloadSimple, title: "Offline viewing", text: "Download the original file or set a storage limit and let Smart Downloads choose what to keep." },
    { icon: ShieldCheck, title: "Parental controls", text: "Choose which libraries and ratings each person can watch. You can also set a bitrate limit per person." },
    { icon: Key, title: "Single sign-on", text: "Use Authentik, Keycloak or another OpenID Connect provider on the web. Approve app sign-ins there and use API keys for scripts." },
    { icon: ChartLine, title: "Server activity", text: "See who’s streaming, which videos need transcoding and how much CPU, memory and bandwidth the server is using." },
    { icon: MusicNotes, title: "Music", text: "Browse your music by artist, album or track." },
  ];

  const apps = [
    { group: "Web and apps", items: [
      { name: "Web", detail: "Included with the server", status: "ready" },
      { name: "Android", detail: "Build an APK for phones, tablets or foldables", status: "preview" },
      { name: "Linux desktop", detail: "Runs on Ubuntu 24.04 and Fedora 43", status: "preview" },
      { name: "iPhone, iPad and Mac", detail: "Untested on Apple hardware", status: "dev" },
      { name: "Windows", detail: "Untested on Windows", status: "dev" },
    ] },
    { group: "TV", items: [
      { name: "Android TV", detail: "Sideload the debug-signed APK", status: "preview" },
      { name: "LG webOS", detail: "Install in Developer Mode. Playback unverified on hardware.", status: "preview" },
      { name: "Samsung Tizen", detail: "Install with Tizen Studio. Playback unverified on hardware.", status: "preview" },
    ] },
    { group: "Server", items: [
      { name: "Linux (x86-64 and ARM64)", detail: "Bundles planned for the first release", status: "preview" },
      { name: "NixOS", detail: "Module with scheduled backups", status: "ready" },
      { name: "macOS (Apple silicon)", detail: "Tested only on a GitHub runner", status: "dev" },
    ] },
  ];
  const statusLabel = { ready: "Works today", preview: "Preview", dev: "In development" };

  const stack = [
    { icon: siRust, name: "Rust" },
    { icon: siGraphql, name: "GraphQL" },
    { icon: siWebassembly, name: "WebAssembly" },
    { icon: siSvelte, name: "Svelte" },
    { icon: siFlutter, name: "Flutter" },
    { icon: siTurso, name: "Turso" },
    { icon: siNixos, name: "Nix" },
  ];

  const promises = ["Accounts stay on your server.", "Streams go directly to you.", "No ads or telemetry."];
  let spoken = $state(0);
  function speak() {
    for (let i = 1; i <= promises.length; i++) setTimeout(() => (spoken = i), i * 380);
  }
</script>

<svelte:head>
  <title>NoFlex · Your media, your server</title>
  <meta name="description" content="NoFlex is a free, self-hosted media server for your movies, shows, music and photos, with apps for the web, phones, desktops and TVs." />
</svelte:head>

<Hero />

<section class="section" id="tour">
  <div class="wrap">
    <header class="section-head center" use:reveal>
      <h2>Start a movie on the TV. Finish it on your phone.</h2>
      <p>NoFlex saves your place on the server. Everyone who signs in has their own watch history.</p>
    </header>
    <Devices />
  </div>
</section>

<section class="section" id="features">
  <div class="glow" aria-hidden="true"></div>
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Smart transcoding</p>
      <h2>Prepare the next episode while the server is idle</h2>
      <p>NoFlex converts upcoming episodes for each of your devices. It pauses the job when someone presses play. You set the CPU and storage limits. Turn on Smart Downloads to copy episodes to your phone over Wi-Fi.</p>
    </header>
    <div use:reveal><ReadyQueue /></div>
    <header class="section-head sub" use:reveal>
      <h3>Why is this movie transcoding?</h3>
      <p>Open playback info to see what your device can play and what the server needs to convert. When it has to encode video, NoFlex tries AV1 first, then HEVC and H.264.</p>
    </header>
    <div use:reveal><Decision /></div>
    <header class="section-head sub" use:reveal>
      <h3>When the connection slows down</h3>
      <p>Auto starts with the original file if your device can play it. If playback stalls, NoFlex switches to a lower bitrate at the same point in the movie. It returns to the original when the connection recovers. You can also pick a quality yourself.</p>
    </header>
    <div use:reveal><Adaptive /></div>
  </div>
</section>

<section class="section" id="friends">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Linked servers</p>
      <h2>Search a friend’s library alongside yours</h2>
      <p>Link a friend’s server to stream or download the movies they share with you. To watch together, open a room and send them the link. Pauses and skips stay in sync.</p>
    </header>
    <div use:reveal><Friends /></div>
  </div>
</section>

<section class="section" id="photos">
  <div class="wrap split reverse">
    <header class="section-head" use:reveal>
      <p class="eyebrow">NoFlex Photos</p>
      <h2>Back up your camera roll</h2>
      <p>Each person you give access to Photos gets a private library on the same server as your movies. Your server indexes the pictures so you can search by person, place or even the words on a sign.</p>
      <ul class="points">
        <li>Resume interrupted uploads and skip files you’ve already backed up.</li>
        <li>Choose smaller AVIF copies or keep originals if your server allows it.</li>
        <li>Share an album without sharing where you took the photos.</li>
      </ul>
      <a class="btn ghost more-link" href="/photos">How Photos works<ArrowRight class="arrow" size={15} /></a>
    </header>
    <div use:reveal><Timeline /></div>
  </div>
</section>

<section class="section" id="search">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Library search</p>
      <h2>Remember the plot but not the title?</h2>
      <p>Search for “the one where a girl raises a dragon” and you’ll find <em>Sintel</em>. NoFlex compares your description with movie and episode summaries as well as looking for exact matches.</p>
      <ul class="points">
        <li>By default, the search model runs on your server’s CPU, GPU or NPU.</li>
        <li>NoFlex builds the index when the server is idle.</li>
        <li>Recommendations take your recent watch history into account.</li>
      </ul>
    </header>
    <div use:reveal><SmartSearch /></div>
  </div>
</section>

<section class="section" id="plugins">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">WebAssembly plugins</p>
      <h2>What can a plugin access?</h2>
      <p>Choose a plugin to see its permissions and a sample audit log. Even the plugins that ship with NoFlex can only contact the hosts they list. They can’t access the database directly.</p>
    </header>
    <div use:reveal><Plugins /></div>
    <p class="aside" use:reveal><PuzzlePiece size={16} />Plugins can use any license. <a href={links.plugins}>Write your own<ArrowUpRight size={14} /></a></p>
  </div>
</section>

<section class="section" id="library">
  <div class="wrap split reverse">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Library scanner</p>
      <h2>Keep your filenames</h2>
      <p>NoFlex reads Plex-style folders, release names and edition tags. It groups 1080p and 4K copies of a season under the same show and picks up artwork and subtitle files next to your videos.</p>
    </header>
    <div use:reveal><Parser /></div>
  </div>
</section>

<section class="section" id="gallery">
  <div class="wrap">
    <header class="section-head center" use:reveal>
      <h2>NoFlex on the web and TV</h2>
    </header>
    <Gallery />
  </div>
</section>

<section class="section" id="more">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <h2>Playback and server settings</h2>
    </header>
    <FeatureGrid items={more} />
  </div>
</section>

<section class="section" id="apps">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <h2>Which platforms can I use?</h2>
      <p>The web player comes with the server. The apps aren’t in stores yet. You can build the previews from source.</p>
    </header>
    <div class="apps">
      {#each apps as group, g}
        <div class="panel" use:reveal style:--i={g}>
          <h3 class="eyebrow">{group.group}</h3>
          <ul>
            {#each group.items as item}
              <li>
                <span><strong>{item.name}</strong><small>{item.detail}</small></span>
                <span class="status {item.status}">{statusLabel[item.status]}</span>
              </li>
            {/each}
          </ul>
        </div>
      {/each}
    </div>
  </div>
</section>

<section class="section promises" id="privacy" use:reveal={speak}>
  <div class="wrap">
    <p class="eyebrow">Privacy</p>
    <ul>
      {#each promises as line, i}
        <li class:on={spoken > i}>{line}</li>
      {/each}
    </ul>
    <p class="lede">NoFlex uses TMDB, TheTVDB and MusicBrainz to identify titles and fetch artwork. It doesn’t send them your media or watch history.</p>
    <a class="btn ghost" href="/privacy">Read the privacy policy<ArrowRight class="arrow" size={15} /></a>
  </div>
</section>

<section class="section" id="open-source">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <h2>Run NoFlex from source</h2>
      <p>The Rust server and all NoFlex apps are free software under the GNU AGPL v3. To run the demo with Blender Studio’s open movies, install Git and Nix first.</p>
      <ul class="stack" aria-label="Built with">
        {#each stack as item}<li><SimpleIcon icon={item.icon} size={15} />{item.name}</li>{/each}
      </ul>
    </header>
    <div class="source" use:reveal>
      <Terminal title="Local demo" lines={["git clone https://github.com/NoFlexMedia/noflex", "cd noflex && nix develop", "just demo up"]} note="The first run downloads about 2 GB of movies. Open http://127.0.0.1:28793 when the server starts." />
      <div class="cards">
        <a class="card" href={links.repo} use:tilt={4}><GithubLogo size={20} weight="fill" /><strong>Source code</strong><small>NoFlexMedia/noflex</small></a>
        <a class="card" href={links.gettingStarted} use:tilt={4}><BookOpen size={20} /><strong>Documentation</strong><small>Build, configure, deploy</small></a>
        <a class="card" href={links.contributing} use:tilt={4}><GitPullRequest size={20} /><strong>Contributing</strong><small>How to submit a patch</small></a>
        <a class="card" href={links.deployment} use:tilt={4}><Snowflake size={20} /><strong>Deployment</strong><small>NixOS, remote access, GPUs</small></a>
      </div>
    </div>
  </div>
</section>

<section class="finale">
  <div class="strip" aria-hidden="true">
    {#each [...stills, ...stills] as item}<img src={backdrop(item.slug)} alt="" width="1600" height="900" loading="lazy" decoding="async" />{/each}
  </div>
  <div class="wrap" use:reveal>
    <h2>Try NoFlex with a sample library</h2>
    <p>Run the demo on your computer before adding your own files.</p>
    <div class="ctas">
      <a class="btn primary lg" href="/demo">Demo instructions<ArrowRight class="arrow" size={18} weight="bold" /></a>
      <a class="btn glass lg" href={links.repo}><GithubLogo size={19} weight="fill" />View on GitHub</a>
    </div>
  </div>
</section>

<style>
  .section-head.sub { margin-top: clamp(64px, 10vh, 110px); }
  .section-head h3 { font-size: clamp(1.5rem, 2.6vw, 2.1rem); font-weight: 700; letter-spacing: -0.035em; }
  #features { overflow: clip; }
  .glow { position: absolute; z-index: -1; top: 10%; left: 50%; width: 70vw; height: 60vh; translate: -50% 0; background: radial-gradient(closest-side, rgb(212 255 90 / 0.07), transparent); pointer-events: none; }

  .split { display: grid; grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr); gap: clamp(32px, 5vw, 80px); align-items: center; }
  .split > .section-head { margin-bottom: 0; }
  .split.reverse > :first-child { order: 2; }
  .points { display: grid; gap: 10px; margin-top: 8px; }
  .more-link { justify-self: start; margin: 6px 0 0 -16px; }
  .points li { display: flex; gap: 10px; color: var(--text-2); font-size: 0.95rem; }
  .points li::before { content: ""; flex: none; width: 6px; height: 6px; margin-top: 0.6em; border-radius: 50%; background: var(--accent); }

  .aside { display: flex; align-items: center; gap: 8px; margin-top: 18px; color: var(--text-3); font-size: 0.88rem; }
  .aside a { display: inline-flex; align-items: center; gap: 3px; color: var(--text); font-weight: 600; transition: color var(--t); }
  .aside a:hover { color: var(--accent); }

  .apps { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 14px; align-items: start; }
  .apps h3 { margin-bottom: 8px; }
  .apps li { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 12px 0; border-top: 1px solid var(--line); }
  .apps li:first-child { border-top: 0; }
  .apps li > span:first-child { display: grid; gap: 2px; min-width: 0; }
  .apps strong { font-size: 0.92rem; font-weight: 600; }
  .apps small { color: var(--text-3); font-size: 0.8rem; }
  .status { flex: none; height: 22px; padding: 0 9px; border-radius: 99px; display: inline-flex; align-items: center; font-size: 0.72rem; font-weight: 650; background: var(--surface-2); color: var(--text-3); }
  .status.ready { background: var(--accent-soft); color: var(--accent); }
  .status.preview { background: rgb(165 220 255 / 0.12); color: var(--focus); }

  .promises { text-align: center; }
  .promises .wrap { display: grid; justify-items: center; gap: 26px; }
  .promises ul { display: grid; gap: 4px; }
  .promises li { font-size: clamp(2.2rem, 6.4vw, 5.2rem); font-weight: 760; letter-spacing: -0.05em; line-height: 1.05; color: var(--surface-3); transition: color 900ms var(--ease-out), transform 900ms var(--ease-out); transform: translateY(8px); }
  .promises li.on { color: var(--text); transform: none; }
  .promises li.on:last-child { color: var(--accent); }
  .promises .lede { max-width: 60ch; color: var(--text-2); font-size: 1.05rem; }

  .stack { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
  .stack li { display: inline-flex; align-items: center; gap: 7px; height: 32px; padding: 0 12px; border-radius: 999px; border: 1px solid var(--line); background: var(--surface); color: var(--text-2); font-size: 0.82rem; font-weight: 550; transition: color var(--t), border-color var(--t); }
  .stack li:hover { color: var(--text); border-color: var(--line-strong); }
  .source { display: grid; gap: 14px; }
  .cards { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .card { display: grid; gap: 2px; padding: 16px; border-radius: var(--r); border: 1px solid var(--line); background: var(--surface); transform: perspective(700px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)); transition: transform 500ms var(--ease-out), background var(--t), border-color var(--t); }
  .card:global([data-tilting]) { transition-duration: 120ms, var(--t), var(--t); }
  .card:hover { background: var(--surface-2); border-color: var(--line-strong); }
  .card :global(svg) { margin-bottom: 10px; color: var(--text-2); }
  .card strong { font-size: 0.94rem; }
  .card small { color: var(--text-3); font-size: 0.8rem; }

  .finale { position: relative; isolation: isolate; overflow: hidden; padding: clamp(110px, 18vh, 200px) 0; text-align: center; }
  .finale .wrap { display: grid; justify-items: center; gap: 18px; }
  .finale h2 { font-size: clamp(2.6rem, 7vw, 5.6rem); font-weight: 760; letter-spacing: -0.05em; line-height: 0.95; }
  .finale p { color: var(--text-2); font-size: 1.1rem; }
  .ctas { display: flex; flex-wrap: wrap; justify-content: center; gap: 12px; margin-top: 10px; }
  .strip { position: absolute; z-index: -1; inset: 50% auto auto 0; display: flex; gap: 16px; width: max-content; translate: 0 -50%; rotate: -6deg; opacity: 0.32; filter: saturate(1.1); animation: slide 90s linear infinite; mask-image: linear-gradient(180deg, transparent, #000 30%, #000 70%, transparent); }
  .strip img { width: 380px; height: auto; aspect-ratio: 16 / 9; object-fit: cover; border-radius: var(--r); }
  .finale::after { content: ""; position: absolute; inset: 0; z-index: -1; background: radial-gradient(ellipse 50% 60% at 50% 50%, rgb(7 8 11 / 0.92), rgb(7 8 11 / 0.5) 70%, var(--bg)); }
  @keyframes slide { to { transform: translateX(-50%); } }

  @media (max-width: 899px) {
    .split { grid-template-columns: minmax(0, 1fr); }
    .split.reverse > :first-child { order: 0; }
    .apps { grid-template-columns: 1fr; }
  }
  @media (max-width: 520px) { .cards { grid-template-columns: 1fr; } }
</style>
