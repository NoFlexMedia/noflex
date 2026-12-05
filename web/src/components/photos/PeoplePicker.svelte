<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Check from "phosphor-svelte/lib/Check";
  import { PhotoPeopleStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import FaceCover from "./FaceCover.svelte";

  /**
   * Pick some of the viewer's own people and pets, by face. `selected` is
   * an array of cluster ids, bound.
   */
  let { selected = $bindable([]) } = $props();
  let people = $state(null);
  let error = $state("");
  $effect(() => {
    request(new PhotoPeopleStore(), {}, { policy: "CacheOrNetwork" })
      .then((data) => { people = [...data.people, ...data.pets].filter((c) => !c.hidden); })
      .catch((cause) => { error = cause.message; });
  });
  function toggle(id) {
    selected = selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id];
  }
</script>

{#if error}
  <p class="quiet">{error}</p>
{:else if !people}
  <div class="skeleton strip" aria-busy="true"></div>
{:else if !people.length}
  <p class="quiet">Nobody’s been recognized in your photos yet. Faces and pets show up here once the server has read them.</p>
{:else}
  <ul class="people" aria-label="People to share">
    {#each people as person (person.id)}
      {@const on = selected.includes(person.id)}
      <li>
        <button type="button" class="person" class:on aria-pressed={on} onclick={() => toggle(person.id)}>
          <span class="face"><FaceCover cover={person.cover} kind={person.kind} size={56} />{#if on}<span class="check"><Check size={12} weight="bold" /></span>{/if}</span>
          <small class:unnamed={!person.name}>{person.name ?? (person.kind === "PET" ? "Pet" : "Unnamed")}</small>
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .people { display: flex; flex-wrap: wrap; gap: 6px; padding: 0; margin: 0; list-style: none; }
  .person { display: grid; justify-items: center; gap: 4px; width: 76px; padding: 6px 2px; border: 0; border-radius: var(--r); background: none; color: var(--text-2); transition: background var(--t) var(--ease-out); }
  .person:hover { background: var(--surface-2); }
  .face { position: relative; }
  .on .face :global(.cover) { outline: 3px solid var(--accent); outline-offset: 2px; }
  .check { position: absolute; right: -2px; bottom: -2px; display: grid; place-items: center; width: 20px; height: 20px; border-radius: 50%; background: var(--accent); color: var(--accent-ink); border: 2px solid var(--bg); }
  small { font-size: 0.76rem; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small.unnamed { color: var(--text-3); }
  .on small { color: var(--text); }
  .skeleton.strip { height: 84px; border-radius: 12px; }
  .quiet { color: var(--text-3); font-size: 0.9rem; }
</style>
