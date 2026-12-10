<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Plus from "phosphor-svelte/lib/Plus";
  import UserPlus from "phosphor-svelte/lib/UserPlus";
  import { ShareDirectoryStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { app } from "$lib/session.svelte.js";
  import Avatar from "$components/Avatar.svelte";
  import VoiceButton from "$components/ui/VoiceButton.svelte";

  /**
   * Whom to share something with (DESIGN.md Sharing with people): for a
   * viewer an administrator lets see who's on the server (`canBrowsePeople`),
   * a search over everyone's names that lists matches as they type; for
   * anyone else, their exact username. `onpick(who)` hears `{ userId }` or
   * `{ username }` and resolves true once they're added, which clears the
   * field. `exclude` holds ids not to offer (who has it already), `beside`
   * draws next to the field (what they may do), `action` names the button.
   */
  let { open = false, exclude = [], busy = false, action = "Share", onpick, beside = null } = $props();

  let browses = $derived(app.viewer?.canBrowsePeople ?? false);
  let text = $state("");
  let found = $state([]);
  let searching = $state(false);
  let timer;
  $effect(() => {
    if (!open || !browses) return;
    const asked = text.trim();
    clearTimeout(timer);
    timer = setTimeout(async () => {
      searching = true;
      try {
        const data = await request(new ShareDirectoryStore(), { text: asked });
        if (text.trim() === asked) found = data.shareDirectory;
      } catch { found = []; } finally { searching = false; }
    }, asked ? 180 : 0);
  });
  let people = $derived(found.filter((person) => !exclude.includes(person.id)));

  async function pick(who) {
    if (await onpick(who)) text = "";
  }
  function submit(event) {
    event.preventDefault();
    if (busy || !text.trim()) return;
    // Enter on a search that found one person picks them; otherwise it's a username.
    pick(browses && people.length === 1 ? { userId: people[0].id } : { username: text.trim() });
  }
</script>

<form class="invite" onsubmit={submit}>
  <label class="field grow">{browses ? "Find someone" : "Username"}<span class="with-voice"><input bind:value={text} autocomplete="off" autocapitalize="none" spellcheck="false" placeholder={browses ? "Name or username" : "Their exact username"} aria-controls={browses ? "share-people" : null} /><VoiceButton bind:value={text} label={browses ? "Find someone" : "Username"} /></span></label>
  {@render beside?.()}
  {#if !browses}<button class="btn primary" disabled={busy || !text.trim()}><UserPlus size={18} />{action}</button>{/if}
</form>
{#if browses}
  <ul class="people" id="share-people" aria-label="People on this server" aria-busy={searching}>
    {#each people as person (person.id)}
      <li><button type="button" class="person" disabled={busy} onclick={() => pick({ userId: person.id })} aria-label="{action === 'Share' ? 'Share with' : action} {person.name} ({person.username})">
        <Avatar user={person} size={36} />
        <span class="who"><strong>{person.name}</strong>{#if person.username !== person.name}<small>{person.username}</small>{/if}</span>
        <span class="add" aria-hidden="true"><Plus size={16} weight="bold" /></span>
      </button></li>
    {:else}
      {#if !searching}<li class="none">{text.trim() ? "Nobody here goes by that name." : "Nobody else to share with."}</li>{/if}
    {/each}
  </ul>
{/if}

<style>
  .invite { display: flex; gap: 10px; align-items: flex-end; flex-wrap: wrap; margin-bottom: 18px; }
  .grow { flex: 1; min-width: 180px; }
  .people { display: grid; gap: 2px; max-height: 264px; overflow-y: auto; margin: -8px 0 16px; padding: 0; list-style: none; }
  .person { display: flex; align-items: center; gap: 12px; width: 100%; padding: 6px 8px; border-radius: var(--r-s); text-align: left; transition: background var(--t), transform var(--t-release) var(--ease-spring); }
  .person:hover:not(:disabled), .person:focus-visible { background: var(--surface-2); outline: none; }
  .person:active:not(:disabled) { transform: scale(var(--press)); transition-duration: var(--t), var(--t-press); }
  .who { display: grid; flex: 1; min-width: 0; }
  .who strong { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who small { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .add { display: grid; place-items: center; flex: none; width: 32px; height: 32px; border-radius: 50%; color: var(--text-2); background: var(--surface-2); }
  .none { padding: 10px 8px; color: var(--text-3); font-size: 0.88rem; }
</style>
