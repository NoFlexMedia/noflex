<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { reveal } from "$lib/actions";

  let { items } = $props();
</script>

<ul class="features">
  {#each items as item, i}
    {@const Icon = item.icon}
    <li class="panel" use:reveal style:--i={i % 3}>
      <span class="icon"><Icon size={20} /></span>
      <h3>{item.title}</h3>
      <p>{item.text}</p>
    </li>
  {/each}
</ul>

<style>
  .features { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 280px), 1fr)); gap: 14px; }
  li { display: grid; align-content: start; gap: 8px; transition: background var(--t), border-color var(--t), transform var(--t-slow) var(--ease-spring); }
  li:hover { background: var(--surface-2); border-color: var(--line-strong); transform: translateY(-3px); }
  .icon { display: grid; place-items: center; width: 40px; height: 40px; margin-bottom: 6px; border-radius: 12px; background: var(--surface-2); color: var(--text-2); transition: background var(--t), color var(--t), transform var(--t-slow) var(--ease-spring); }
  li:hover .icon { background: var(--accent); color: var(--accent-ink); transform: rotate(-6deg) scale(1.06); }
  h3 { font-size: 1rem; }
  p { color: var(--text-2); font-size: 0.9rem; }
</style>
