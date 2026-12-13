<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import ArrowUpRight from "phosphor-svelte/lib/ArrowUpRight";
  import ArrowsClockwise from "phosphor-svelte/lib/ArrowsClockwise";
  import Aperture from "phosphor-svelte/lib/Aperture";
  import Broom from "phosphor-svelte/lib/Broom";
  import CalendarHeart from "phosphor-svelte/lib/CalendarHeart";
  import CopySimple from "phosphor-svelte/lib/CopySimple";
  import Crop from "phosphor-svelte/lib/Crop";
  import DeviceMobile from "phosphor-svelte/lib/DeviceMobile";
  import Export from "phosphor-svelte/lib/Export";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import Heart from "phosphor-svelte/lib/Heart";
  import ImagesSquare from "phosphor-svelte/lib/ImagesSquare";
  import Key from "phosphor-svelte/lib/Key";
  import Link from "phosphor-svelte/lib/Link";
  import LockKey from "phosphor-svelte/lib/LockKey";
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import MapTrifold from "phosphor-svelte/lib/MapTrifold";
  import Panorama from "phosphor-svelte/lib/Panorama";
  import ShareNetwork from "phosphor-svelte/lib/ShareNetwork";
  import Stack from "phosphor-svelte/lib/Stack";
  import Sun from "phosphor-svelte/lib/Sun";
  import TextT from "phosphor-svelte/lib/TextT";
  import UploadSimple from "phosphor-svelte/lib/UploadSimple";
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import UsersThree from "phosphor-svelte/lib/UsersThree";
  import FeatureGrid from "$components/FeatureGrid.svelte";
  import PrivacyStep from "$components/photos/PrivacyStep.svelte";
  import Saver from "$components/photos/Saver.svelte";
  import Smart from "$components/photos/Smart.svelte";
  import Timeline from "$components/photos/Timeline.svelte";
  import { reveal } from "$lib/actions";
  import { links } from "$lib/site";

  const backup = [
    { icon: DeviceMobile, title: "Phone backup", text: "Pick the albums to back up in the background. The app uses Wi-Fi by default and can wait until you plug in your phone." },
    { icon: ArrowsClockwise, title: "Interrupted uploads", text: "The app skips files that are already on the server. If the connection drops, the upload resumes where it stopped." },
    { icon: Broom, title: "Free up space", text: "Before deleting a file from your phone, the app checks again that the server has an exact copy." },
    { icon: UploadSimple, title: "Drag and drop", text: "Drop photos and videos into your browser or select a whole folder. On Android, you can also share files to NoFlex from other apps." },
    { icon: FileZip, title: "Google Takeout", text: "Import your archives with their albums, dates, locations, descriptions and favorites. NoFlex reads the extra details from the files Google includes with each photo." },
    { icon: FolderOpen, title: "Server folders", text: "An administrator can add an existing folder to your library. NoFlex leaves the files untouched and skips them on the next import." },
  ];

  const sharing = [
    { icon: ImagesSquare, title: "Shared albums", text: "Choose who can view an album and who can add photos. Members can like and comment on individual pictures." },
    { icon: UsersThree, title: "Partner sharing", text: "Share your library with one person. Limit it to photos taken after a date or photos of specific people. Your partner decides whether to include them in their timeline." },
    { icon: Link, title: "Public links", text: "Send a link to an album or a few photos. You can set a password, add an expiration date and allow downloads. Public links never include originals." },
    { icon: Heart, title: "Favorites, archive and trash", text: "Mark favorites, hide archived photos from the timeline and restore deleted photos for 30 days." },
    { icon: Export, title: "Library export", text: "Download a ZIP in Google Takeout format. It includes your albums, edits and favorites so you can import them again." },
  ];

  const smart = [
    { icon: MagnifyingGlass, title: "Photo search", text: "Describe a scene in your own language, or search by person, place, month, year or camera." },
    { icon: UserCircle, title: "People and pets", text: "Give names to people and pets that NoFlex groups together. Face recognition requires an administrator to accept the model’s terms first." },
    { icon: MapTrifold, title: "Places", text: "NoFlex looks up place names offline. If an administrator enables the map, your server downloads and caches the map tiles for you." },
    { icon: TextT, title: "Text in photos", text: "Search for the name of a store on a receipt or a phrase in a screenshot." },
    { icon: CopySimple, title: "Duplicates", text: "Review similar shots side by side. Pick the ones to keep and move the rest to the trash." },
    { icon: CalendarHeart, title: "Memories", text: "See photos from this day in past years alongside recent highlights." },
  ];

  const captures = [
    { icon: Crop, title: "Reversible edits", text: "Crop, rotate, adjust lighting and color, apply filters or trim video. You can undo edits at any time." },
    { icon: Aperture, title: "Live and Motion Photos", text: "Play the clip in an Apple Live Photo or a Google or Samsung Motion Photo. With Top Shot, you can pick a different frame as the still." },
    { icon: Stack, title: "Bursts and RAW+JPEG", text: "Browse a burst as one item and open it to see each frame. RAW files stay paired with their JPEGs." },
    { icon: Panorama, title: "360° panoramas", text: "Drag to look around a photo sphere." },
    { icon: Sun, title: "HEIC, HEVC and HDR", text: "Import HEIC photos and HEVC videos directly. The server can convert HEVC to AV1 for browser playback and preserves HDR gain maps in photo copies." },
  ];
</script>

<svelte:head>
  <title>Photos · NoFlex</title>
  <meta name="description" content="Back up photos and videos to your NoFlex server. Search by person, pet, place or text and share albums with friends and family." />
</svelte:head>

<section class="intro">
  <div class="wrap split">
    <header>
      <p class="eyebrow">NoFlex Photos</p>
      <h1>Your photos,<br /><span>your server.</span></h1>
      <p class="lede">Back up photos and videos from your phone to the server you already use for movies. Each person gets a separate library. Search and face recognition run on the server.</p>
      <p class="note"><span class="dot warn"></span>NoFlex is pre-alpha. Keep a separate backup of your originals.</p>
      <div class="ctas">
        <a class="btn primary lg" href="/download">Get NoFlex<ArrowRight class="arrow" size={18} weight="bold" /></a>
        <a class="btn ghost lg" href="{links.deployment}#photos">Setup guide<ArrowUpRight size={16} /></a>
      </div>
    </header>
    <div class="fade-up"><Timeline /></div>
  </div>
</section>

<section class="section" id="backup">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Backup and import</p>
      <h2>How to add photos and videos</h2>
    </header>
    <FeatureGrid items={backup} />
  </div>
</section>

<section class="section" id="saver">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Storage saver</p>
      <h2>What happens to the originals?</h2>
      <p>Storage saver creates a compressed copy and deletes the original after a grace period. The default is 30 days. In our test of 26 photos, AVIF copies averaged 39% of the original file size.</p>
      <ul class="points">
        <li>Choose AVIF or JPEG and a resolution limit. The default is 50 megapixels.</li>
        <li>NoFlex always keeps RAW files. It also keeps the original if the copy wouldn’t save space.</li>
        <li>Videos and motion clips use AV1. If your server allows it, choose Full fidelity to keep originals.</li>
      </ul>
    </header>
    <div use:reveal><Saver /></div>
  </div>
</section>

<section class="section" id="private">
  <div class="wrap split reverse">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Privacy</p>
      <h2>Who can see your photos?</h2>
      <p>In NoFlex, administrators can see how much space you use, but they can’t browse your library. Someone with access to the server itself can still read photos outside the Locked Folder.</p>
      <ul class="facts">
        <li><Key size={18} /><span><strong>Disk encryption.</strong> By default, NoFlex encrypts each file, including thumbnails, with a separate key. The server decrypts files for viewing and search.</span></li>
        <li><LockKey size={18} /><span><strong>Locked Folder.</strong> These photos stay out of search and your timeline. Your passphrase unlocks them. The server can read them while the folder is open.</span></li>
        <li><ShareNetwork size={18} /><span><strong>Location.</strong> Downloads, shared albums and partner sharing leave out GPS coordinates unless you include them. Public links always hide location data.</span></li>
      </ul>
      <a class="btn ghost more-link" href="/privacy#photos">What the server keeps<ArrowRight class="arrow" size={15} /></a>
    </header>
    <div use:reveal><PrivacyStep /></div>
  </div>
</section>

<section class="section" id="sharing">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <h2>Share a few photos or a whole library</h2>
      <p>Photos you share count against your storage limit, not the recipient’s.</p>
    </header>
    <FeatureGrid items={sharing} />
  </div>
</section>

<section class="section" id="smart">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Local search</p>
      <h2>Search for “the ferry at sunset”</h2>
      <p>You don’t need to remember the date or add tags. NoFlex downloads the search models the first time it needs them and analyzes your pictures on your server’s CPU or GPU.</p>
    </header>
    <div use:reveal><Smart /></div>
  </div>
  <div class="wrap grid-after"><FeatureGrid items={smart} /></div>
</section>

<section class="section" id="captures">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <h2>Photo formats and editing</h2>
    </header>
    <FeatureGrid items={captures} />
  </div>
</section>

<section class="section built-in" id="built-in">
  <div class="wrap">
    <header class="section-head center" use:reveal>
      <h2>Where to find Photos</h2>
      <p>Open Photos in the NoFlex app or in your browser. You can search photos and movies together and manage backups from your account.</p>
    </header>
    <div class="ctas center" use:reveal>
      <a class="btn primary lg" href="/download">Get NoFlex<ArrowRight class="arrow" size={18} weight="bold" /></a>
      <a class="btn glass lg" href="/#features">Media server features</a>
    </div>
  </div>
</section>

<style>
  .intro { padding: calc(var(--topbar-h) + clamp(40px, 9vh, 96px)) 0 clamp(40px, 8vh, 90px); }
  .intro .split { align-items: start; }
  .intro header { display: grid; gap: 18px; justify-items: start; }
  @media (min-width: 900px) { .intro header { padding-top: clamp(0px, 6vh, 64px); } }
  h1 { font-size: clamp(2.8rem, 6.4vw, 5.2rem); font-weight: 760; letter-spacing: -0.05em; line-height: 0.95; }
  h1 span { color: var(--accent); }
  .lede { max-width: 54ch; color: var(--text-2); font-size: clamp(1.02rem, 1.4vw, 1.18rem); }
  .note { display: inline-flex; align-items: center; gap: 10px; color: var(--text-3); font-size: 0.88rem; }
  .ctas { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 6px; }
  .ctas.center { justify-content: center; }

  .split { display: grid; grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr); gap: clamp(32px, 5vw, 80px); align-items: center; }
  .split > .section-head { margin-bottom: 0; }
  .split.reverse > :first-child { order: 2; }
  .grid-after { margin-top: clamp(40px, 7vh, 72px); }
  .points { display: grid; gap: 10px; margin-top: 8px; }
  .points li { display: flex; gap: 10px; color: var(--text-2); font-size: 0.95rem; }
  .points li::before { content: ""; flex: none; width: 6px; height: 6px; margin-top: 0.6em; border-radius: 50%; background: var(--accent); }
  .facts { display: grid; gap: 14px; margin-top: 8px; }
  .facts li { display: flex; gap: 12px; color: var(--text-2); font-size: 0.95rem; }
  .facts :global(svg) { flex: none; margin-top: 2px; color: var(--accent); }
  .facts strong { color: var(--text); font-weight: 600; }
  .more-link { justify-self: start; margin: 6px 0 0 -16px; }

  .built-in { text-align: center; }
  .built-in .section-head { margin-bottom: 28px; }

  @media (max-width: 899px) {
    .split { grid-template-columns: 1fr; }
    .split.reverse > :first-child { order: 0; }
  }
</style>
