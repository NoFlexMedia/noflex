<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Doc from "$components/Doc.svelte";
  import { links } from "$lib/site";

  const toc = [
    ["software", "The software"],
    ["content", "Your content"],
    ["servers", "Running a server"],
    ["providers", "Metadata providers"],
    ["stores", "App stores"],
    ["warranty", "No warranty"],
    ["marks", "Name and logo"],
    ["changes", "Changes"],
  ];
</script>

<svelte:head>
  <title>Terms of use · NoFlex</title>
  <meta name="description" content="The terms for using NoFlex's apps, server software and website." />
</svelte:head>

<Doc eyebrow="Legal" title="Terms of use" lede="These terms cover the NoFlex apps, server and website. The GNU AGPL v3 governs the source code." updated="12 December 2026" {toc}>
  <h2 id="software">The software</h2>
  <p>NoFlex is free software under the <a href={links.license}>GNU Affero General Public License, version 3</a>. You can run, study, modify and share the code under that license. If you run a modified version, its users must be able to get the corresponding source code. Plugins may use any license. See <a href={links.pluginLicensing}>Plugin licensing</a> for details.</p>
  <p>“We” and “us” refer to the maintainers of the <a href={links.repo}>NoFlex open source project on GitHub</a>. Contributors sign the project’s <a href={links.cla}>contributor license agreement</a>.</p>

  <h2 id="content">Your content</h2>
  <p>NoFlex doesn't come with or provide any films, shows, music or other media. It plays what you add to your own server. You're responsible for having the right to the media you add, stream and share, and for complying with the law where you live. Don't use NoFlex to infringe anyone's copyright.</p>

  <h2 id="servers">Running a server</h2>
  <p>If you run a server for others, you’re responsible for who you invite, what you share, server security and the personal data the server stores. See our <a href="/privacy">privacy policy</a> for details you can share with your users.</p>

  <h2 id="providers">Metadata providers</h2>
  <p>A server identifies titles using TMDB, TheTVDB and MusicBrainz, whose own terms apply to their data and artwork. NoFlex ships shared keys for TMDB and TheTVDB for personal, non-commercial use. If you use NoFlex commercially, use your own keys under those providers' terms.</p>

  <h2 id="stores">App stores</h2>
  <p>If you get a NoFlex app from an app store, that store's terms also apply to how you download and use it. For the App Store, Apple's <a href="https://www.apple.com/legal/internet-services/itunes/dev/stdeula/">standard licensed application end user license agreement</a> applies, and the source of every app stays available to you under the AGPL.</p>

  <h2 id="warranty">No warranty</h2>
  <p>NoFlex is pre-release software, made available “as is”, without warranties of any kind, to the extent the law allows. We aren't liable for any loss arising from its use, including lost data, again to the extent the law allows. Keep backups of what matters to you. Sections 15 and 16 of the AGPL say the same for the code.</p>

  <h2 id="marks">Name and logo</h2>
  <p>The NoFlex name and logo identify the official project. You're welcome to use them to refer to NoFlex. If you distribute a changed version, give it a name and logo that make clear it isn't the official one. Other names and logos on this site belong to their owners.</p>

  <h2 id="changes">Changes</h2>
  <p>We'll post changes to these terms here with a new date. Ask about them in <a href={links.discussions}>GitHub Discussions</a>.</p>
</Doc>
