<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Devices (DESIGN.md Music): where the music plays. Picking one of the
     viewer's NoFlex devices hands it the queue from where it is; picking this
     browser brings it back. What's picked also becomes where Play goes. A Cast
     device in this tab's session takes the queue too, a window of it at a
     time (`cast.svelte.ts`); AirPlay takes one title at a time, so it isn't
     offered for a queue. -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import { connect } from "$lib/connect.svelte.js";
  import { bringHere, moveTo, music } from "$lib/music/player.svelte.js";
  import DeviceIcon from "$components/DeviceIcon.svelte";

  let { onclose } = $props();

  let devices = $derived(connect.available.filter((item) => !item.via || item.via === "cast"));
  let busy = $state(null);

  async function pick(id) {
    busy = id ?? "here";
    try {
      connect.setTarget(id);
      if (id && id !== music.remote) await moveTo(id);
      else if (!id && music.remote) await bringHere();
    } finally {
      busy = null;
    }
  }
</script>

<div class="head">
  <h3>Devices</h3>
  <button class="btn ghost sm" onclick={onclose}>Done</button>
</div>

<div class="body">
  <p class="lead">Play on</p>
  <ul>
    <li>
      <button class="device" class:on={!music.remote} aria-pressed={!music.remote} onclick={() => pick(null)} disabled={!!busy}>
        <DeviceIcon device={null} client="NoFlex Web" size={20} />
        <span class="what"><strong>This browser</strong><small>{music.remote ? "Bring the music back here" : "Playing here"}</small></span>
        {#if busy === "here"}<span class="spinner sm"></span>{:else if !music.remote}<Check size={17} />{/if}
      </button>
    </li>
    {#each devices as item (item.device.id)}
      {@const on = music.remote === item.device.id}
      <li>
        <button class="device" class:on aria-pressed={on} onclick={() => pick(item.device.id)} disabled={!!busy}>
          <DeviceIcon device={item.device.name} client={item.device.client} size={20} />
          <span class="what"><strong>{item.device.name}</strong><small>{on ? "Playing there" : item.playback?.work ? `Playing ${item.playback.work.title}` : "Ready"}</small></span>
          {#if busy === item.device.id}<span class="spinner sm"></span>{:else if on}<Check size={17} />{/if}
        </button>
      </li>
    {/each}
  </ul>
  {#if !devices.length}<p class="note">Your other devices show here while NoFlex is open on them and they let themselves be played on, as does a Cast device once you connect to it with the Cast button.</p>{/if}
</div>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; padding: 12px 12px 8px 16px; border-bottom: 1px solid var(--line); }
  h3 { font-size: 1rem; }
  .body { overflow-y: auto; padding: 8px 8px 16px; }
  .lead { padding: 8px 8px 6px; color: var(--text-3); font-size: 0.76rem; font-weight: 650; letter-spacing: 0.06em; text-transform: uppercase; }
  ul { display: grid; gap: 2px; }
  .device { display: flex; align-items: center; gap: 12px; width: 100%; padding: 10px; border-radius: var(--r); text-align: left; color: var(--text-2); transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  .device:hover { background: var(--surface-2); color: var(--text); }
  .device:active { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .device.on { color: var(--accent); }
  .what { display: grid; flex: 1; min-width: 0; }
  .what strong { color: var(--text); font-size: 0.92rem; font-weight: 600; }
  .what small { color: var(--text-3); font-size: 0.8rem; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .note { padding: 12px 10px; color: var(--text-3); font-size: 0.86rem; }
</style>
