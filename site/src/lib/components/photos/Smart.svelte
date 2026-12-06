<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
  import MapPin from "phosphor-svelte/lib/MapPin";
  import PawPrint from "phosphor-svelte/lib/PawPrint";
  import { pet, portrait, scene } from "$lib/scenes";

  const people = [
    { name: "Ana", art: portrait("#e8b896", "#5b7bd5", "linear-gradient(160deg, #a5dcff, #6f8cc7)") },
    { name: "Tomás", art: portrait("#c98d66", "#d4ff5a", "linear-gradient(160deg, #ffc9a5, #d98b6b)") },
    { name: "Mei", art: portrait("#f1cfb0", "#b9a5ff", "linear-gradient(160deg, #c9f0d6, #6fb38b)") },
    { name: "Biscuit", pet: true, art: pet("#d9a35f", "linear-gradient(160deg, #f6e7c8, #cfa56d)") },
    { name: "Juniper", pet: true, art: pet("#3b3b44", "linear-gradient(160deg, #d6d9f0, #8d93c9)") },
  ];
  const places = [["Lisbon", 48, "beach"], ["Kyoto", 160, "autumn"], ["Tromsø", 22, "aurora"]];
  // Kinds of search NoFlex answers, as photoSearch documents them.
  const queries = ["the ferry at sunset", "receipt from the garden centre", "Biscuit in the snow", "Kyoto 2024"];
</script>

<div class="smart panel" role="img" aria-label="People and pets, places, and searches run on the server">
  <div class="search"><MagnifyingGlass size={16} /><span>{queries[0]}</span></div>
  <div class="others">{#each queries.slice(1) as q}<span class="chip">{q}</span>{/each}</div>
  <p class="eyebrow">People and pets</p>
  <ul class="people">
    {#each people as p}
      <li><span class="face" style:background={p.art}></span><small>{#if p.pet}<PawPrint size={11} weight="fill" />{/if}{p.name}</small></li>
    {/each}
  </ul>
  <p class="eyebrow">Places</p>
  <ul class="places">
    {#each places as [name, count, art]}
      <li style:background={scene(art, 4 / 3)}><span><MapPin size={12} weight="fill" />{name}<small>{count}</small></span></li>
    {/each}
  </ul>
</div>

<style>
  .smart { display: grid; gap: 14px; padding: 20px; box-shadow: var(--shadow-3); background: rgb(14 16 21 / 0.9); }
  .search { display: flex; align-items: center; gap: 10px; height: 46px; padding: 0 16px; border-radius: var(--r); background: rgb(255 255 255 / 0.05); border: 1px solid rgb(165 220 255 / 0.45); box-shadow: 0 0 0 4px rgb(165 220 255 / 0.1); color: var(--text-3); }
  .search span { color: var(--text); font-size: 0.95rem; }
  .others { display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 6px; }
  .others .chip { height: 24px; font-size: 0.74rem; }
  .people { display: flex; gap: 12px; margin-bottom: 6px; overflow: hidden; }
  .people li { display: grid; justify-items: center; gap: 6px; }
  .face { width: 62px; height: 62px; border-radius: 50%; }
  .people small { display: inline-flex; align-items: center; gap: 3px; color: var(--text-2); font-size: 0.76rem; font-weight: 550; }
  .places { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .places li { position: relative; aspect-ratio: 4 / 3; border-radius: 9px; overflow: hidden; }
  .places span { position: absolute; inset: auto 0 0; display: flex; align-items: center; gap: 4px; padding: 18px 9px 7px; background: linear-gradient(transparent, rgb(0 0 0 / 0.6)); color: #fff; font-size: 0.78rem; font-weight: 600; }
  .places small { margin-left: auto; opacity: 0.75; font-weight: 500; }
  @media (max-width: 420px) { .face { width: 50px; height: 50px; } }
</style>
