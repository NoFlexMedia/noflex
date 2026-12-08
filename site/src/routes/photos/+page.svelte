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
    { icon: DeviceMobile, title: "Camera-roll backup", text: "The NoFlex app backs up the albums you pick in the background, on Wi-Fi only unless you say otherwise, and can wait for a charger." },
    { icon: ArrowsClockwise, title: "Resumable, never twice", text: "Each file is checked against the library by its checksum before it's sent, and an interrupted upload carries on from the last byte the server has." },
    { icon: Broom, title: "Free up space", text: "Remove the phone's copies of what's backed up. Just before anything goes, the server is asked again whether it holds each file's exact bytes." },
    { icon: UploadSimple, title: "Drag and drop", text: "Drop photos and videos onto the web client, or pick a whole folder. Android's share sheet sends them from any app." },
    { icon: FileZip, title: "Google Takeout", text: "Bring your archives in as they are. When each photo was taken, where, its description and whether it was a favorite come from Takeout's sidecar files, and album folders become albums." },
    { icon: FolderOpen, title: "Folders on the server", text: "An administrator can attach a folder already on the server to your library. It's only read, never changed, and importing it again takes only what's new." },
  ];

  const sharing = [
    { icon: ImagesSquare, title: "Albums", text: "Your own albums, and shared ones where each member is a viewer or a contributor who adds photos of their own. Likes and comments keep the conversation beside the photos." },
    { icon: UsersThree, title: "Partner sharing", text: "Share your whole library with one person, from a date you choose or only the photos with certain people in them. They choose whether it joins their own timeline." },
    { icon: Link, title: "Public links", text: "A link to an album or a few photos for anyone, with an expiry date and a password if you want them, and downloads only if you allow it. Originals are never offered." },
    { icon: Heart, title: "Favorites, archive and trash", text: "Favorite what you love, archive what you'd rather not see in the timeline, and get back anything deleted for 30 days." },
    { icon: Export, title: "Take it with you", text: "Export the whole library as one zip laid out like a Google Takeout, with albums, edits and favorites in its sidecars, which reads back into NoFlex and elsewhere." },
  ];

  const smart = [
    { icon: MagnifyingGlass, title: "Search by what's in it", text: "Describe a photo in any language. Search also weighs the text in it, where it was taken, who's in it, the month or year and the camera." },
    { icon: UserCircle, title: "People and pets", text: "Faces and animals are grouped into people and individual pets to name. Face recognition starts only once an administrator accepts its model's terms." },
    { icon: MapTrifold, title: "Places", text: "Every photo with a location is named from an offline gazetteer. The map is off until an administrator turns it on; its tiles then come through your server, which keeps them, so your device never contacts the map's host." },
    { icon: TextT, title: "Text in photos", text: "Signs, receipts and screenshots are read on the server, so you can find a photo by the words in it." },
    { icon: CopySimple, title: "Duplicates", text: "Near-identical shots are gathered for review: keep the best of each group and the rest go to the trash." },
    { icon: CalendarHeart, title: "Memories", text: "On this day in years past, and recent highlights, picked from your own library." },
  ];

  const captures = [
    { icon: Crop, title: "A non-destructive editor", text: "Crop, straighten, rotate and flip, adjust light and colour, add a filter or trim a video. The original stays as it was, and an edit can be undone at any time." },
    { icon: Aperture, title: "Live and Motion Photos", text: "Apple's Live Photos, Google's and Samsung's Motion Photos play their clip, and Top Shot's other frames can stand in for the photo." },
    { icon: Stack, title: "Bursts and RAW+JPEG", text: "A burst is one photo with its frames behind it, and a RAW shot alongside a JPEG is kept with it as one." },
    { icon: Panorama, title: "360° panoramas", text: "Photo spheres open in a viewer you can look around in." },
    { icon: Sun, title: "HEIC, HEVC and HDR", text: "Photos and videos come in as phones make them. HEVC videos become AV1 that browsers play, on the server's graphics card or processor as you choose, and an HDR photo's gain map is kept in its copy." },
  ];
</script>

<svelte:head>
  <title>Photos · NoFlex</title>
  <meta name="description" content="A private Photos library on your own NoFlex server: phone backup, a storage saver, encryption on disk, albums and sharing, and search, people and places worked out on the server." />
</svelte:head>

<section class="intro">
  <div class="wrap split">
    <header>
      <p class="eyebrow">NoFlex Photos</p>
      <h1>Your photos,<br /><span>your server.</span></h1>
      <p class="lede">Anyone you allow on your server can keep a private Photos library: backed up from their phone, kept small by a storage saver, and searchable by what's in each picture. All of it runs on the server, in the same NoFlex you watch on.</p>
      <p class="note"><span class="dot warn"></span>NoFlex is pre-alpha. Keep another copy of any photo that matters.</p>
      <div class="ctas">
        <a class="btn primary lg" href="/download">Get NoFlex<ArrowRight class="arrow" size={18} weight="bold" /></a>
        <a class="btn ghost lg" href="{links.deployment}#photos">Setting it up<ArrowUpRight size={16} /></a>
      </div>
    </header>
    <div class="fade-up"><Timeline /></div>
  </div>
</section>

<section class="section" id="backup">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Backup and import</p>
      <h2>Every photo, from wherever it is now.</h2>
      <p>Turn on backup in the NoFlex app and your camera roll goes to your server. Bring the rest from the web, from a folder, or from a Google Takeout.</p>
    </header>
    <FeatureGrid items={backup} />
  </div>
</section>

<section class="section" id="saver">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Storage saver</p>
      <h2>Smaller copies that look the same.</h2>
      <p>Each photo gets a very high quality AVIF copy that carries its details along. After a grace period, 30 days by default, the copy takes the original's place. In our tests on 10–16 MP photos, the copy averaged about a third of the JPEG's size.</p>
      <ul class="points">
        <li>AVIF by default, or JPEG if you'd rather, at a size limit you choose that's generous by default</li>
        <li>A photo whose copy wouldn't save space keeps its original, and so does every RAW file</li>
        <li>Videos and motion clips get AV1 copies; keep anything at full fidelity where your administrator allows originals</li>
      </ul>
    </header>
    <div use:reveal><Saver /></div>
  </div>
</section>

<section class="section" id="private">
  <div class="wrap split reverse">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Private by design</p>
      <h2>Yours, even on a shared server.</h2>
      <p>Your library is yours alone. Administrators decide who gets one, how much space it has and whether originals may be kept; in NoFlex they can see how much space yours takes, never what's in it.</p>
      <ul class="facts">
        <li><Key size={18} /><span><strong>Encrypted on disk.</strong> Every file in a library, thumbnails included, is sealed with XChaCha20-Poly1305 under a key of its own, unless its owner turns that off. The server decrypts them to show and search them, so only the Locked Folder keeps photos from whoever runs it.</span></li>
        <li><LockKey size={18} /><span><strong>A Locked Folder.</strong> Photos sealed under your passphrase, left out of the timeline, search and every listing. The server can open them only while you have the folder open.</span></li>
        <li><ShareNetwork size={18} /><span><strong>A privacy step.</strong> Downloads leave out where photos were taken unless you keep it. Shared albums and partners see a location only if you choose, and public links never show one.</span></li>
      </ul>
      <a class="btn ghost more-link" href="/privacy#photos">What the server keeps<ArrowRight class="arrow" size={15} /></a>
    </header>
    <div use:reveal><PrivacyStep /></div>
  </div>
</section>

<section class="section" id="sharing">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Organize and share</p>
      <h2>Share the trip, not where you live.</h2>
      <p>Albums, a partner's library and public links, each showing exactly what you chose. Photos you share stay in your library and count against your space alone.</p>
    </header>
    <FeatureGrid items={sharing} />
  </div>
</section>

<section class="section" id="smart">
  <div class="wrap split">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Smart, on your server</p>
      <h2>Find a photo from half a memory.</h2>
      <p>People, pets, places, the text in each picture and what it shows are worked out by models on your server, on its CPU or GPU. They download once, the first time Photos needs them, and no photo leaves the server to be read.</p>
    </header>
    <div use:reveal><Smart /></div>
  </div>
  <div class="wrap grid-after"><FeatureGrid items={smart} /></div>
</section>

<section class="section" id="captures">
  <div class="wrap">
    <header class="section-head" use:reveal>
      <p class="eyebrow">Every kind of capture</p>
      <h2>More than one picture, kept together.</h2>
      <p>Phones capture motion, bursts and depth alongside a photo. NoFlex keeps each capture whole and edits without touching what you took.</p>
    </header>
    <FeatureGrid items={captures} />
  </div>
</section>

<section class="section built-in" id="built-in">
  <div class="wrap">
    <header class="section-head center" use:reveal>
      <p class="eyebrow">Built in</p>
      <h2>Part of NoFlex, not another app.</h2>
      <p>Photos sits beside your films and shows on the web and in the NoFlex app, with one search across both and its settings under your account. There's no second server to run and no second sign-in.</p>
    </header>
    <div class="ctas center" use:reveal>
      <a class="btn primary lg" href="/download">Get NoFlex<ArrowRight class="arrow" size={18} weight="bold" /></a>
      <a class="btn glass lg" href="/#features">See the rest of NoFlex</a>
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
