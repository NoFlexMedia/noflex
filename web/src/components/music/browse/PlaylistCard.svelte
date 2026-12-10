<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import Sparkle from "phosphor-svelte/lib/Sparkle";
  import { music, playMusic } from "$lib/music/player.svelte.js";
  import { whose } from "$lib/music/playlists.js";
  import PlaylistArt from "./PlaylistArt.svelte";

  /**
   * A playlist (`MusicPlaylistCard`) as a card: its cover, its name, whose it
   * is when it's shared with the viewer ("Ana’s"), and Play. Music kept on the
   * device passes its own `href`, `kind` line and `onplay`, for a station or
   * mix that has no page on the server.
   */
  let { playlist, href = `/music/playlists/${playlist.id}`, kind = null, onplay = () => playMusic({ playlist: playlist.id }) } = $props();

  let playable = $derived(playlist.items.nodes.length > 0);
  let shared = $derived(!!playlist.access && playlist.access !== "OWNER" && !!playlist.owner);
  let busy = $derived(music.preparing === playlist.id);
</script>

<div class="playlist">
  <a class="hit" {href} aria-label={playlist.smart ? `${playlist.title}, smart playlist` : playlist.title}>
    <span class="art"><PlaylistArt {playlist} width={190} /></span>
    <span class="caption"><strong>{playlist.title}</strong><small>{#if kind}{kind}{:else if shared}{#if playlist.smart}<Sparkle size={12} weight="fill" />{/if} {whose(playlist)}{:else if playlist.smart}<Sparkle size={12} weight="fill" /> Smart playlist{:else}Playlist{/if}</small></span>
  </a>
  {#if playable}
    <button class="go" class:busy aria-label="Play {playlist.title}" onclick={onplay} disabled={busy}>{#if busy}<span class="spinner sm"></span>{:else}<Play size={16} weight="fill" />{/if}</button>
  {/if}
</div>

<style>
  .playlist { position: relative; min-width: 0; }
  .hit { display: grid; gap: 10px; outline: none; }
  .art { position: relative; display: grid; aspect-ratio: 1; border-radius: var(--r); overflow: hidden; background: var(--surface-2); box-shadow: 0 8px 22px -14px rgb(0 0 0 / 0.9); transition: transform var(--t-lift) var(--ease-out), scale var(--t-release) var(--ease-spring); }
  .hit:hover .art, .hit:focus-visible .art { transform: translateY(var(--lift)); }
  .hit:active .art { scale: var(--press); }
  .hit:focus-visible .art { outline: 2px solid var(--focus); outline-offset: 3px; }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .caption strong { font-weight: 600; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .caption small { display: inline-flex; align-items: center; gap: 4px; color: var(--text-3); font-size: 0.8rem; }
  .go { position: absolute; top: 0; right: 0; margin: calc(100% - 50px) 10px 0 0; display: grid; place-items: center; width: 40px; height: 40px; border-radius: 50%; background: rgb(255 255 255 / 0.92); color: #0b0c0f; opacity: 0; transform: scale(0.7); transition: opacity 260ms var(--ease-out), transform 360ms var(--ease-spring), background var(--t); }
  .go :global(svg) { margin-left: 2px; }
  .go:hover { background: var(--accent); }
  .playlist:hover .go, .go:focus-visible, .go.busy { opacity: 1; transform: none; }
  @media (hover: none) { .go { display: none; } }
</style>
