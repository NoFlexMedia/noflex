<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Play from "phosphor-svelte/lib/Play";
  import X from "phosphor-svelte/lib/X";
  import { DeletePlayQueueStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { music, resumeQueue } from "$lib/music/player.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Cover from "./Cover.svelte";

  /** One of the viewer's queues (`PlayQueueSummary`): where it was left, picked up with a tap. */
  let { queue } = $props();

  let at = $derived(queue.items.find((item) => item.itemId === queue.currentItemId) ?? queue.items[0]);
  let busy = $derived(music.preparing === queue.id);
  let line = $derived(queue.radio ? "Station" : at?.track ? at.track.title : `${queue.length} ${queue.length === 1 ? "track" : "tracks"}`);
  // The list drops it through `@list`; nothing else holds it.
  const forget = () => attempt(() => request(new DeletePlayQueueStore(), { id: queue.id }));
</script>

<div class="resume">
  <button class="hit" onclick={() => resumeQueue(queue.id)} disabled={busy} aria-label="Pick up {queue.title}, {line}">
    <span class="art">
      {#if at?.track}<Cover work={at.track} width={190} />{:else}<span class="blank"></span>{/if}
      <span class="go" class:busy>{#if busy}<span class="spinner sm"></span>{:else}<Play size={16} weight="fill" />{/if}</span>
    </span>
    <span class="caption"><strong>{queue.title}</strong><small>{line}</small></span>
  </button>
  <button class="forget" aria-label="Forget {queue.title}" title="Forget" onclick={forget}><X size={14} weight="bold" /></button>
</div>

<style>
  .resume { position: relative; min-width: 0; }
  .hit { display: grid; gap: 10px; width: 100%; text-align: left; outline: none; }
  .art { position: relative; display: block; border-radius: var(--r); box-shadow: 0 8px 22px -14px rgb(0 0 0 / 0.9); transition: transform var(--t-lift) var(--ease-out), scale var(--t-release) var(--ease-spring); }
  .blank { display: block; aspect-ratio: 1; border-radius: var(--r); background: var(--surface-2); }
  .hit:hover .art, .hit:focus-visible .art { transform: translateY(var(--lift)); }
  .hit:active .art { scale: var(--press); }
  .hit:focus-visible .art { outline: 2px solid var(--focus); outline-offset: 3px; }
  .go { position: absolute; right: 10px; bottom: 10px; display: grid; place-items: center; width: 40px; height: 40px; border-radius: 50%; background: rgb(255 255 255 / 0.92); color: #0b0c0f; opacity: 0; transform: scale(0.7); transition: opacity 260ms var(--ease-out), transform 360ms var(--ease-spring); }
  .go :global(svg) { margin-left: 2px; }
  .hit:hover .go, .hit:focus-visible .go, .go.busy { opacity: 1; transform: none; }
  .caption { display: grid; gap: 2px; padding: 0 2px; min-width: 0; }
  .caption strong { font-weight: 600; font-size: 0.92rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .caption small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .forget { position: absolute; top: 8px; right: 8px; display: grid; place-items: center; width: 28px; height: 28px; border-radius: 50%; background: rgb(7 8 11 / 0.62); backdrop-filter: blur(10px); color: var(--text); opacity: 0; transition: opacity var(--t); }
  .resume:hover .forget, .forget:focus-visible { opacity: 1; }
  @media (hover: none) { .go { display: none; } .forget { opacity: 1; } }
</style>
