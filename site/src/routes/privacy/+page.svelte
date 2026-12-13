<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Doc from "$components/Doc.svelte";
  import { links } from "$lib/site";

  const toc = [
    ["summary", "Summary"],
    ["scope", "What this covers"],
    ["us", "What we collect"],
    ["server", "Your NoFlex server"],
    ["device", "On your device"],
    ["third-parties", "Services your server may contact"],
    ["platforms", "App stores and platforms"],
    ["permissions", "App permissions"],
    ["deletion", "Deleting your data"],
    ["children", "Children"],
    ["rights", "Your rights"],
    ["changes", "Changes"],
    ["contact", "Contact"],
  ];
</script>

<svelte:head>
  <title>Privacy policy · NoFlex</title>
  <meta name="description" content="What NoFlex stores on your device and server, who can access it and which outside services your server may contact." />
</svelte:head>

<Doc eyebrow="Legal" title="Privacy policy" lede="Your NoFlex server stores your account, library and watch history. We don’t have access to that server." updated="12 December 2026" {toc}>
  <h2 id="summary">Summary</h2>
  <ul>
    <li><strong>We don’t collect data through the apps.</strong> They contain no analytics, crash reporting, advertising or tracking code. You don’t need an account with us.</li>
    <li><strong>The person who runs your server</strong> (the <em>operator</em>) is responsible for your account and watch history. If you host NoFlex yourself, you’re the operator.</li>
    <li><strong>Your apps stream directly from the servers you connect to.</strong> Your media never passes through us.</li>
    <li><strong>By default, the server uses TMDB, TheTVDB and MusicBrainz</strong> to identify titles. It can also download missing search and photo models. See <a href="#third-parties">which services your server may contact</a>.</li>
  </ul>

  <h2 id="scope">What this covers</h2>
  <p>This policy covers the NoFlex apps for phones, tablets, computers and TVs, the web client built into the server, the NoFlex server software, and this website, noflex.dev. NoFlex is made by Christopher Tam (“we”, “us”), who maintains the project.</p>
  <p>We maintain the software. Your server operator manages the server. We can’t view, change or delete the data on it.</p>

  <h2 id="us">What we collect</h2>
  <h3>Through the apps and the server</h3>
  <p>Nothing. The apps and the server contain no analytics, telemetry, crash reporting, advertising or tracking code, and don't check in with us for updates or anything else.</p>
  <h3>On this website</h3>
  <p>This site sets no cookies and runs no analytics. It's hosted by Cloudflare, which, like any web host, processes your IP address and browser details to deliver pages and protect the site from abuse, under <a href="https://www.cloudflare.com/privacypolicy/">Cloudflare's privacy policy</a>. We don't use that data to identify you.</p>
  <h3>When you contact us</h3>
  <p>You can contact us through <a href={links.repo}>GitHub</a>. Issues, discussions and pull requests there are public, and governed by <a href="https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement">GitHub's privacy statement</a>. You can edit or delete what you post.</p>

  <h2 id="server">Your NoFlex server</h2>
  <p>The server stores the following account data in its database. Server administrators can see this data.</p>
  <table>
    <thead><tr><th>What</th><th>Why</th></tr></thead>
    <tbody>
      <tr><td>Username, display name, role, and an optional profile picture</td><td>To sign you in and show who's watching. Pictures are re-encoded so only the pixels are kept.</td></tr>
      <tr><td>Your password and PIN, as one-way hashes</td><td>To check them. Nobody, administrators included, can read them back.</td></tr>
      <tr><td>Watch history, positions, ratings, favorites and playlists</td><td>To resume where you left off, keep track of what you've seen, and recommend what to watch next.</td></tr>
      <tr><td>Your devices and sessions: device name, app and version, what the device can play, IP address, and when it was last used</td><td>To keep you signed in, choose a version each device can play, and let you see and sign out your devices.</td></tr>
      <tr><td>An activity log of sign-ins and administrative actions, which can include IP addresses</td><td>So administrators can see what happened on their server.</td></tr>
      <tr><td>If you use them: the email of an account you sign in with through your operator's single sign-on, tokens for services you link (such as Trakt), and keys for friends' servers you link</td><td>To sign you in and connect to those services on your behalf.</td></tr>
    </tbody>
  </table>
  <p>Database backups and server logs can contain copies of this data. The operator sets how long to keep them. By default, the server keeps database backups for a week.</p>
  <h3 id="photos">Photos</h3>
  <p>If you use Photos, the server also stores:</p>
  <ul>
    <li><strong>Your photos and videos</strong> and their metadata, including the date, location and camera.</li>
    <li><strong>Search data:</strong> groups of faces and pets you can name, place names, text found in pictures, labels and a numerical representation of each image. The server analyzes the pictures locally.</li>
    <li><strong>Your activity:</strong> albums, favorites, edits, likes, comments, who you share with and the links you create.</li>
  </ul>
  <p>Administrators can see your storage usage in NoFlex but can’t browse your private library in the app. The server decrypts photos for viewing and search, so someone with access to the server itself can see them.</p>
  <p>NoFlex encrypts photo and video files on disk unless you turn encryption off. The server stores the other information above in its database. NoFlex encrypts new databases on disk, but databases created before it supported encryption remain unencrypted.</p>
  <p>The Locked Folder uses a separate key protected by your passphrase. The server can read those files only while you have the folder open. Someone who controls the server could capture the key at that point.</p>
  <p>Shared album members and partners can see the photos you share, but they see locations only if you choose to include them. Anyone with a public link can view the shared photos and videos until the link expires or you delete it. Public links omit locations and camera details.</p>

  <h2 id="device">On your device</h2>
  <ul>
    <li><strong>Apps for phones, tablets and computers</strong> keep your sign-in tokens in the system's secure storage (Keychain on Apple devices), plus the server's address, a random identifier for the device, your settings, anything you download for offline viewing, and a cache of artwork. Downloads are excluded from iCloud backups.</li>
    <li><strong>The web client</strong> keeps your sign-in for the browser tab only (session storage), and remembers a random device identifier and a few preferences such as volume. It sets no cookies.</li>
    <li><strong>The TV app</strong> keeps your sign-in, the server's address and your settings in the TV's app storage.</li>
  </ul>
  <p>The apps send your device's name (for example, the model of your phone or your computer's name) to your server, so you can tell your devices apart in your account, where you can also sign any of them out.</p>

  <h2 id="third-parties">Services your server may contact</h2>
  <h3>On by default</h3>
  <p>To identify titles and fetch artwork, a server sends what it read from your file and folder names (titles, years, episode numbers) and the IDs those services use, along with the server's IP address, to:</p>
  <ul>
    <li><a href="https://www.themoviedb.org/privacy-policy">The Movie Database (TMDB)</a></li>
    <li><a href="https://thetvdb.com/privacy-policy">TheTVDB</a></li>
    <li><a href="https://metabrainz.org/privacy">MusicBrainz</a></li>
  </ul>
  <p>NoFlex doesn’t send these services your account information, watch history or media. Your apps load artwork from your server.</p>
  <p>When a search or photo model is missing, the server can download it from its provider, such as Hugging Face, or from a mirror the operator chooses. The download host sees the server’s IP address, not your photos, searches or account details. The operator can disable automatic downloads.</p>
  <h3>Only if the operator sets them up</h3>
  <ul>
    <li><strong>Single sign-on</strong> (OpenID Connect): your sign-in goes through the provider your operator chose.</li>
    <li><strong>Trakt:</strong> if you link your Trakt account, what you watch and how far you got is sent to Trakt.</li>
    <li><strong>OpenSubtitles:</strong> if the operator adds an OpenSubtitles API key and you search for subtitles, the server sends OpenSubtitles.com the title's name, year and IDs, the languages you asked for, and a fingerprint of the file (its size and a hash of its first and last 64 KB), along with the server's IP address. Nothing about you or your account is sent. <a href="https://www.opensubtitles.com/en/privacy">OpenSubtitles' privacy policy</a> applies.</li>
    <li><strong>OMDb:</strong> if the operator adds an OMDb API key, the server sends OMDb each title's IMDb ID with that key, along with the server's IP address, to fetch its IMDb, Rotten Tomatoes and Metacritic ratings. Nothing about you or your account is sent. <a href="https://www.omdbapi.com/legal.htm">OMDb's terms</a> apply.</li>
    <li><strong>Webhooks:</strong> events such as what's playing, including usernames and titles, go to the address the operator configured.</li>
    <li><strong>A remote embedding service:</strong> NoFlex understands searches with a model that runs on the server itself. If an operator points it at an outside service instead, synopses and the searches people type are sent there.</li>
    <li><strong>The map in Photos:</strong> if the operator enables the map, the server requests tiles from <a href="https://openfreemap.org/">OpenFreeMap</a> and caches them. OpenFreeMap sees the server’s IP address and the map areas requested. It doesn’t receive photos or their GPS coordinates. Your device loads the map from your server.</li>
    <li><strong>Google Cast:</strong> if the operator turns it on, the web client loads Google's Cast software from Google when you use it in Chrome, and a Cast device you play to receives the stream's address, the title and its artwork. NoFlex's receiver also receives a limited playback token to report your place directly to your server while you watch, even after the sender disconnects; it does not receive your sign-in or refresh token. <a href="https://policies.google.com/privacy">Google's privacy policy</a> applies.</li>
  </ul>
  <h3>Friends' servers</h3>
  <p>Your app connects directly to a linked server using a key that server issued to you. For titles both servers have, the app shares the title, your playback position and whether you finished watching. You can turn off this sync for each linked server. The other operator’s privacy practices apply to data they receive.</p>

  <h2 id="platforms">App stores and platforms</h2>
  <p>If you download NoFlex from an app store, the store handles the download under its own privacy policy. Stores may share aggregate statistics with us, such as download counts, and crash reports if you've agreed to share them with developers in your device's settings. Your device's operating system may also have its own services, such as the system web view on Android TV, that work under the platform's policies.</p>

  <h2 id="permissions">App permissions</h2>
  <ul>
    <li><strong>Network and local network:</strong> to reach your server, which is often on your home network. On iPhone, iPad and Mac, the system asks before the app can see devices on your local network.</li>
    <li><strong>Notifications</strong> (Android): to show the progress of downloads. Nothing is pushed from a server.</li>
    <li><strong>Background activity:</strong> to finish downloads and keep Smart Downloads up to date while the app isn't open.</li>
    <li><strong>Picture-in-picture:</strong> to keep playing in a small window.</li>
    <li><strong>Photos and videos</strong> (if you use Photos): to back up the ones you choose, or all of them, to your server, with where they were taken (Android asks for that separately), and to remove ones already backed up from your device when you ask to free up space. Saving a photo from your server adds it to your device's photos. Otherwise, only the picture you choose as your profile picture is uploaded.</li>
  </ul>

  <h2 id="deletion">Deleting your data</h2>
  <ul>
    <li><strong>Your account:</strong> delete it yourself from your account settings in the app or the web client. <a href="/delete-account">How to delete your account</a> has the steps. This removes your account and everything tied to it from the server, though the operator's backups and logs keep copies until they expire.</li>
    <li><strong>On your device:</strong> signing out removes that account's sign-in and downloads from the app. Uninstalling the app removes everything it stored.</li>
  </ul>

  <h2 id="children">Children</h2>
  <p>NoFlex isn't directed at children, and we collect no data from anyone, children included. Operators can give younger viewers their own accounts with parental controls: allowed ratings, libraries, and a PIN on the profile.</p>

  <h2 id="rights">Your rights</h2>
  <p>Depending on where you live, laws such as the GDPR or CCPA may give you the right to access, correct, delete or transfer your personal data. Contact your server operator to exercise those rights. You can also review your sessions and devices, edit your details and delete your account in NoFlex.</p>
  <p>We don’t hold personal data from the apps or servers. We don’t sell or share personal data.</p>

  <h2 id="changes">Changes</h2>
  <p>We'll post any change to this policy on this page with a new date, and note significant changes in the release notes.</p>

  <h2 id="contact">Contact</h2>
  <p>Christopher Tam maintains NoFlex. Ask about this policy in <a href={links.discussions}>GitHub Discussions</a>, and report a security issue privately through <a href={links.advisories}>GitHub's security advisories</a>.</p>
</Doc>
