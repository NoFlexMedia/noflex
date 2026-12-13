<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Doc from "$components/Doc.svelte";
  import { links } from "$lib/site";

  const toc = [
    ["steps", "Delete your account"],
    ["deleted", "What's deleted"],
    ["kept", "What's kept"],
    ["administrators", "If you're the administrator"],
    ["cannot", "If you can't sign in"],
  ];
</script>

<svelte:head>
  <title>Delete your account · NoFlex</title>
  <meta name="description" content="How to delete your NoFlex account, what's removed, and what's kept." />
</svelte:head>

<Doc eyebrow="Help" title="Delete your account" lede="You can delete your account in the NoFlex app or in a browser. If you’re the last administrator, deleting your account resets the entire server." {toc}>
  <p>This page is for the NoFlex apps by Christopher Tam, on every platform.</p>

  <h2 id="steps">Delete your account</h2>
  <h3>In the app</h3>
  <ol class="steps">
    <li>Open NoFlex and go to <strong>You</strong>.</li>
    <li>In <strong>Profile</strong>, choose <strong>Delete account</strong>.</li>
    <li>Enter your password and choose <strong>Delete account</strong> to confirm.</li>
  </ol>
  <h3>On the web</h3>
  <ol class="steps">
    <li>Open your NoFlex server's address in a browser and sign in.</li>
    <li>Open your profile menu, then <strong>Account</strong>.</li>
    <li>At the bottom of <strong>Profile</strong>, choose <strong>Delete account</strong> and confirm with your password.</li>
  </ol>
  <p>If you use single sign-on and don’t have a NoFlex password, type your username to confirm.</p>
  <p>NoFlex signs you out on all devices immediately. The server removes your data in the background.</p>

  <h2 id="deleted">What's deleted</h2>
  <ul>
    <li>Your account: username, display name, password, PIN and profile picture.</li>
    <li>What you've watched, your progress, ratings, favorites and playlists.</li>
    <li>Your Photos library, including all photos and videos in the Locked Folder, albums, comments, shares and links.</li>
    <li>Your devices, sessions and API keys, and anything prepared only for your devices.</li>
    <li>Links to services such as Trakt or your sign-in provider, and the tokens for those services.</li>
    <li>Watch rooms you host, invites you created, and the offline copies you made.</li>
    <li>Entries about you in the server's activity log.</li>
  </ul>
  <p>The app also removes that account's sign-in and downloads from your device.</p>

  <h2 id="kept">What's kept</h2>
  <ul>
    <li><strong>Backups and logs:</strong> the server operator’s retention settings determine how long copies remain in database backups, photo backups and log files. The default for database backups is one week.</li>
    <li><strong>Linked servers:</strong> deleting your account doesn’t erase watch history shared with a friend’s server. Delete your account there too, or ask its operator for help.</li>
    <li><strong>Server media files:</strong> deleting your account doesn’t delete files in the server’s shared media folders.</li>
  </ul>

  <h2 id="administrators">If you're the administrator</h2>
  <p>If another administrator remains, only your account is deleted.</p>
  <p><strong>Deleting the last administrator’s account resets the whole server.</strong> NoFlex erases every account, all watch history, libraries, settings, prepared files and cached data. It keeps the server’s media files, configuration file and backups.</p>
  <p>NoFlex warns you before the reset and asks you to type <strong>delete everything</strong> along with your password. After the reset, the server returns to first-time setup.</p>

  <h2 id="cannot">If you can't sign in</h2>
  <p>Ask the person who runs your NoFlex server to delete your account. Administrators can delete any account from <strong>Administration → Users</strong>.</p>
  <p>We can’t access your server or delete accounts for you. If you need help finding your administrator, ask in <a href={links.discussions}>GitHub Discussions</a>.</p>
</Doc>

<style>
  .steps { display: grid; gap: 0.6em; padding-left: 0; counter-reset: step; }
  .steps li { position: relative; padding-left: 2.2em; counter-increment: step; }
  .steps li::before { content: counter(step); position: absolute; left: 0; top: 0.1em; display: grid; place-items: center; width: 1.5em; height: 1.5em; border-radius: 50%; background: var(--accent-soft); color: var(--accent); font-size: 0.82em; font-weight: 700; }
</style>
