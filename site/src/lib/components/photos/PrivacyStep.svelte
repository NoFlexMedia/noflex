<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import LockKey from "phosphor-svelte/lib/LockKey";
  import { scene } from "$lib/scenes";

  // As web/src/components/photos/DownloadStep.svelte asks it.
  const options = [
    { title: "Remove location", detail: "GPS and place names in the files", on: true },
    { title: "Remove all other details (camera, dates…)", detail: "Keeps only what the picture needs to show right, like its orientation, colours and HDR", on: false },
  ];
  const picked = ["beach", "lake", "autumn", "meadow"];
</script>

<div class="stack">
  <div class="dialog panel" role="img" aria-label="The step before a download, with Remove location switched on">
    <div class="picked">
      {#each picked as name}<span style:background={scene(name)}></span>{/each}
      <strong>Download 4 photos</strong>
    </div>
    {#each options as option}
      <div class="option">
        <span class="switch" class:on={option.on}></span>
        <span><strong>{option.title}</strong><small>{option.detail}</small></span>
      </div>
    {/each}
    <p class="note">Nothing is re-encoded: only the files' details are rewritten.</p>
    <div class="actions"><span class="btn ghost sm">Cancel</span><span class="btn primary sm">Download</span></div>
  </div>
  <div class="locked panel" role="img" aria-label="A Locked Folder asking for its passphrase">
    <span class="icon"><LockKey size={20} weight="fill" /></span>
    <span><strong>Locked Folder</strong><small>Enter your passphrase to open it</small></span>
    <span class="dots" aria-hidden="true">{#each Array(8) as _}<i></i>{/each}</span>
  </div>
</div>

<style>
  .stack { display: grid; gap: 14px; }
  .dialog { display: grid; gap: 16px; padding: 20px; box-shadow: var(--shadow-3); background: rgb(14 16 21 / 0.9); }
  .picked { display: flex; align-items: center; }
  .picked span { width: 34px; height: 34px; margin-right: -10px; border-radius: 8px; border: 2px solid rgb(14 16 21); }
  .picked strong { margin-left: 22px; font-size: 1rem; }
  .option { display: flex; align-items: center; gap: 12px; }
  .option > span:last-child { display: grid; gap: 2px; }
  .option strong { font-size: 0.9rem; font-weight: 600; }
  .option small { color: var(--text-3); font-size: 0.78rem; }
  .switch { position: relative; flex: none; width: 36px; height: 22px; border-radius: 99px; background: var(--surface-3); transition: background var(--t); }
  .switch::after { content: ""; position: absolute; top: 3px; left: 3px; width: 16px; height: 16px; border-radius: 50%; background: var(--text-2); transition: transform var(--t) var(--ease-spring); }
  .switch.on { background: var(--accent); }
  .switch.on::after { transform: translateX(14px); background: var(--accent-ink); }
  .note { color: var(--text-3); font-size: 0.78rem; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; }
  .actions .btn { pointer-events: none; }
  .locked { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 14px; padding: 16px 20px; }
  .locked .icon { display: grid; place-items: center; width: 40px; height: 40px; border-radius: 12px; background: var(--accent-soft); color: var(--accent); }
  .locked > span:nth-child(2) { display: grid; }
  .locked strong { font-size: 0.92rem; }
  .locked small { color: var(--text-3); font-size: 0.78rem; }
  .dots { display: flex; gap: 5px; }
  .dots i { width: 7px; height: 7px; border-radius: 50%; background: var(--text-2); }
  @media (max-width: 420px) { .dots { display: none; } }
</style>
