<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import "../app.css";
  import { onNavigate } from "$app/navigation";
  import { untrack } from "svelte";
  import { Tooltip } from "bits-ui";
  import IconContext from "phosphor-svelte/lib/IconContext";
  import UserMinus from "phosphor-svelte/lib/UserMinus";
  import { cast } from "$lib/cast.svelte.js";
  import { connect } from "$lib/connect.svelte.js";
  import { player } from "$lib/playback.svelte.js";
  import { reportSoon, useReceiver } from "$lib/receiver.svelte.js";
  import { followReports, loadReporting } from "$lib/reports.svelte.js";
  import { followRequests, loadDiscovery } from "$lib/requests.svelte.js";
  import { app, listenOffline, start } from "$lib/session.svelte.js";
  import { forgetMorph, nameSource, nameTarget, settleMorph } from "$lib/transition.js";
  import { ambient, palette, prefersReducedMotion, toggleSidebar } from "$lib/ui.svelte.js";
  import AuthScreen from "$components/AuthScreen.svelte";
  import BrandMark from "$components/BrandMark.svelte";
  import CommandPalette from "$components/CommandPalette.svelte";
  import ConfirmHost from "$components/ConfirmHost.svelte";
  import MobileNav from "$components/MobileNav.svelte";
  import NavProgress from "$components/NavProgress.svelte";
  import RemoteBar from "$components/RemoteBar.svelte";
  import RequestDialog from "$components/discover/RequestDialog.svelte";
  import ReportDialog from "$components/reports/ReportDialog.svelte";
  import Player from "$components/Player.svelte";
  import AudiobookPlayer from "$components/books/AudiobookPlayer.svelte";
  import { audiobook } from "$lib/audiobook.svelte.js";
  import { followRemote, music } from "$lib/music/player.svelte.js";
  import { musicSettings } from "$lib/music/settings.svelte.js";
  import MusicBar from "$components/music/player/MusicBar.svelte";
  import NowPlaying from "$components/music/player/NowPlaying.svelte";
  import MixBuilder from "$components/music/browse/MixBuilder.svelte";
  import Sidebar from "$components/Sidebar.svelte";
  import State from "$components/State.svelte";
  import { navigating, page } from "$app/state";
  import { deactivateServer, servers } from "$lib/servers.svelte.js";
  import Toaster from "$components/Toaster.svelte";
  import ShortcutsDialog from "$components/ShortcutsDialog.svelte";
  import { musicKey, shortcutsHelp } from "$lib/shortcuts.svelte.js";
  import Topbar from "$components/Topbar.svelte";
  import WorkMenu from "$components/WorkMenu.svelte";
  import ManageSheet from "$components/detail/ManageSheet.svelte";

  let { children } = $props();

  // Leaving a linked server's title or library returns to home, unless it's still playing.
  // A title's loader activates its server mid-navigation, while `page` still
  // says where we came from, so go by where we're headed.
  $effect(() => {
    const url = navigating.to?.url ?? page.url;
    const onServer = url.pathname.startsWith("/works/") || url.pathname.startsWith("/read/") || (url.pathname.startsWith("/libraries/") && url.searchParams.has("server"));
    if (servers.active && !player.current && !onServer) deactivateServer();
  });

  start();
  // A library title's page, or one outside the library: both morph from and to their cards.
  const TITLE = /^\/(works|discover\/(movie|series))\//;

  // The viewer's other devices, for as long as they are signed in (and the server's there).
  let live = $derived(app.phase === "app" && !app.offline);
  $effect(() => { if (live) return connect.run(); });
  $effect(() => { if (live) return useReceiver(); });
  $effect(() => { if (live) return cast.run(); });
  // Request status shows live on every card and page, for as long as the viewer is signed in.
  $effect(() => { if (live) return followRequests(); });
  $effect(() => { if (live && app.viewer?.id) void loadDiscovery(); });
  // So are problem reports, which the bell and Administration → Reports follow.
  $effect(() => { if (live) return followReports(); });
  $effect(() => { if (live && app.viewer?.id) void loadReporting(); });
  // Music's settings are the signed-in viewer's on this browser.
  $effect(() => { musicSettings.load(app.viewer?.id); });
  // Music playing on another device follows what that device reports.
  $effect(() => { connect.devices; connect.external; connect.now; if (music.remote) untrack(followRemote); });
  // The viewer's other devices hear at once when music here starts, stops or moves on.
  $effect(() => { music.playing; music.current?.itemId; untrack(reportSoon); });

  onNavigate((navigation) => {
    const from = navigation.from?.url.pathname ?? "";
    const to = navigation.to?.url.pathname ?? "";
    if (!TITLE.test(from) && !TITLE.test(to)) forgetMorph();
    if (!document.startViewTransition || prefersReducedMotion() || from === to) return;
    const morphing = nameSource();
    return new Promise((resolve) => {
      const transition = document.startViewTransition(async () => {
        resolve();
        await navigation.complete;
        if (morphing && !(await nameTarget())) document.documentElement.dataset.morph = "out";
      });
      transition.finished.finally(settleMorph);
      if (navigation.type !== "popstate") holdScroll(transition);
    });
  });

  // On Firefox for Android, SvelteKit's reset to the top doesn't always outlast
  // the transition, and a page opened from far down shows up halfway scrolled.
  // Where SvelteKit left it stands, unless the viewer has scrolled since.
  async function holdScroll(transition) {
    if (!(await transition.updateCallbackDone.then(() => true, () => false))) return;
    const x = scrollX, y = scrollY;
    let moved = false;
    const input = () => (moved = true);
    const kinds = ["wheel", "touchstart", "keydown", "pointerdown"];
    for (const kind of kinds) addEventListener(kind, input, { capture: true, passive: true });
    await transition.finished.catch(() => {});
    for (const kind of kinds) removeEventListener(kind, input, { capture: true });
    if (!moved && (scrollX !== x || scrollY !== y)) scrollTo(x, y);
  }

  function shortcuts(event) {
    if (app.phase !== "app" || (player.current && !player.mini)) return;
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName ?? "") || document.activeElement?.isContentEditable;
    if ((event.key === "k" && (event.metaKey || event.ctrlKey)) || (event.key === "/" && !typing)) {
      event.preventDefault();
      palette.open = !palette.open;
    } else if (event.key === "[" && !typing && !event.metaKey && !event.ctrlKey && !event.altKey && matchMedia("(min-width: 760px)").matches) {
      event.preventDefault();
      toggleSidebar();
    } else if (event.key === "?" && !typing && !event.metaKey && !event.ctrlKey && !event.altKey) {
      event.preventDefault();
      shortcutsHelp.open = !shortcutsHelp.open;
    } else {
      musicKey(event);
    }
  }
</script>

<svelte:window onkeydown={shortcuts} />
<svelte:head><meta name="theme-color" content="#07080b" /></svelte:head>

<!-- Icons are decorative unless a call site names them. -->
<IconContext values={{ size: 20, "aria-hidden": "true" }}>
<Tooltip.Provider delayDuration={350} disableHoverableContent>
  {#if app.phase === "boot"}
    <main class="boot" id="main" aria-busy="true">
      <BrandMark size={52} intro />
      <span class="sr-only">Opening NoFlex</span>
    </main>
  {:else if app.phase === "error"}
    <main class="boot" id="main">
      <State kind="error" title="NoFlex couldn’t start" message={app.error} action={start} changeServer>
        <!-- Music kept here plays without the server: whose, since this tab has no session to say. -->
        {#each app.keptAccounts as account (account.account)}
          <button class="btn sm" onclick={() => listenOffline(account)}>Listen to {app.keptAccounts.length > 1 ? `${account.viewer.name || account.viewer.username}’s` : "your"} downloads</button>
        {/each}
      </State>
    </main>
  {:else if app.phase === "resetting"}
    <main class="boot" id="main" aria-busy="true"><State kind="loading" title="This server is being erased" message="Its last administrator deleted their account, so every account, library and setting is going, and everyone is signed out. Media files stay where they are. This page moves on to setup once it’s done." /></main>
  {:else if app.phase === "gone"}
    <main class="boot" id="main"><State icon={UserMinus} title="Your account is deleted" message="Everything that was yours on this server is gone, and every device you were signed in on is signed out. The server and everyone else on it carry on as before." action={() => (app.phase = "auth")} actionLabel="Back to sign in" /></main>
  {:else if app.phase === "auth" && page.url.pathname === "/invite"}
    {@render children()}
  {:else if page.url.pathname.startsWith("/s/") && (app.phase === "auth" || app.phase === "setup" || app.viewer)}
    <!-- A public link opens the same for anyone, signed in or not, without the app around it. -->
    {@render children()}
  {:else if app.phase === "auth" || app.phase === "setup"}
    <AuthScreen />
  {:else if app.viewer && (page.url.pathname === "/welcome" || page.url.pathname.startsWith("/read/"))}
    <!-- The reader is the whole screen: no navigation around the page. -->
    {@render children()}
  {:else if app.viewer}
    <div class="ambient" style:--ambient={ambient.color ?? undefined} aria-hidden="true"></div>
    <a class="skip" href="#main">Skip to content</a>
    <Sidebar />
    <Topbar />
    <main id="main" class="main nav-follow" class:listening={!!audiobook.current} class:music={!!music.current} tabindex="-1">{@render children()}</main>
    <MobileNav />
    {#if !player.current && !music.current}<RemoteBar />{/if}
    <MusicBar placement="phone" />
    <CommandPalette bind:open={palette.open} />
    <WorkMenu />
    <ManageSheet />
    <RequestDialog />
    <ReportDialog />
    {#if player.current}<Player playback={player.current} />{/if}
    <AudiobookPlayer />
    <NowPlaying />
    {#if !music.expanded}<ShortcutsDialog />{/if}
    <MixBuilder />
  {/if}
  <NavProgress />
  <Toaster />
  <ConfirmHost />
</Tooltip.Provider>
</IconContext>

<style>
  .boot { min-height: 100dvh; display: grid; place-items: center; }
  .boot :global(svg) { animation: breathe 1.6s var(--ease-in-out) infinite; }
  @keyframes breathe { 50% { transform: scale(0.94); opacity: 0.85; } }
  .main { margin-left: var(--nav-w); min-height: 100dvh; outline: none; }
  .ambient { position: fixed; inset: 0 0 auto 0; height: 90vh; z-index: -1; pointer-events: none; background-color: rgb(var(--ambient) / 0.34); mask-image: radial-gradient(120% 70% at 60% -10%, #000 0%, transparent 70%); transition: background-color 1.2s var(--ease-out); }
  .skip { position: fixed; z-index: 200; left: 12px; top: -60px; padding: 10px 14px; border-radius: 10px; background: var(--accent); color: var(--accent-ink); font-weight: 650; transition: top var(--t); }
  .skip:focus { top: 12px; }
  /* Room for the audiobook's bar, so it never covers the end of a page. */
  .main.listening { padding-bottom: 88px; }
  @media (max-width: 759px) { .main { padding-bottom: 72px; } .main.listening, .main.music { padding-bottom: 148px; } }
</style>
