<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import CloudArrowUp from "phosphor-svelte/lib/CloudArrowUp";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import MinusCircle from "phosphor-svelte/lib/MinusCircle";
  import Users from "phosphor-svelte/lib/Users";
  import { graphql } from "$houdini";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import PhotoModels from "$components/admin/PhotoModels.svelte";
  import PhotoVideoPolicy from "$components/admin/PhotoVideoPolicy.svelte";
  import EncryptionChoice from "$components/photos/EncryptionChoice.svelte";
  import Choices from "$components/ui/Choices.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  /**
   * Photos is a library each person keeps for themselves, not one the
   * administrator fills. Here they decide whether to keep one, how it's
   * stored, and what the server may do with everyone's.
   */
  let { setNav: claimed } = $props();
  // Kept from mount: read later, the prop would hand out the next step's setter.
  const setNav = untrack(() => claimed);

  const create = graphql(`
    mutation SetupPhotoLibrary($name: String!, $encrypted: Boolean!) { createPhotoLibrary(name: $name, encrypted: $encrypted) { libraryId } }
  `);
  let has = $derived(!!app.photos.libraryId);
  let want = $state("yes");
  let name = $state("Photos");
  let encrypted = $state(true);

  async function make() {
    const made = await attempt(() => create.mutate({ name: name.trim() || "Photos", encrypted }), encrypted ? "Your Photos library is ready, encrypted" : "Your Photos library is ready");
    if (!made) return true;
    app.photos = { ...app.photos, libraryId: made.data.createPhotoLibrary.libraryId };
  }
  $effect(() => setNav(!has && want === "yes" ? { label: "Create my library", action: make, disabled: !name.trim() } : { label: "Continue", action: null, disabled: false }));
</script>

<Step eyebrow="Your own pictures" title="Photos" lead="Photos is a private library for each person: their phone’s camera roll, backed up here and searchable by who, where and what’s in them. Nobody else sees into it, administrators included, unless its owner shares." wide>
  {#if has}
    <p class="s-note"><CheckCircle size={16} weight="fill" /><span>You already keep a Photos library here. Its settings are in Account → Photos.</span></p>
  {:else}
    <Choices bind:value={want} label="Keep your own photos here" columns={2} items={[
      { value: "yes", title: "Keep my photos here", body: "Upload from the browser, or back up a phone with the app. You can bring in a Google Takeout too.", icon: CloudArrowUp, note: "Recommended" },
      { value: "no", title: "Not now", body: "Photos stays out of your navigation until you start a library from Account → Photos.", icon: MinusCircle },
    ]} />
    {#if want === "yes"}
      <div class="create">
        <label class="field">Library name<input bind:value={name} autocomplete="off" /></label>
        <EncryptionChoice bind:checked={encrypted} />
      </div>
    {/if}
  {/if}

  <section class="s-section">
    <h2>Recognising what’s in them</h2>
    <p>Models find people, pets, places, text and duplicates, on this server. Most download the first time Photos needs them. One whose license allows only some uses waits for you to read its terms.</p>
    <PhotoModels />
  </section>

  <section class="s-card others">
    <div class="s-card-head"><span class="s-icon"><Users size={20} /></span><div><h3>Everyone else</h3><small>Photos is off for other accounts until you allow it</small></div></div>
    <p>When you add people, decide per person in Administration → Users → Restrictions whether they may keep a library, how much space it may take, and whether it must be encrypted.</p>
  </section>

  <Learn title="How videos are kept" icon={FilmStrip} controls>
    <PhotoVideoPolicy />
  </Learn>

  <Learn title="Originals, the storage saver, and encryption">
    <p><strong>Originals</strong> are kept exactly as they came off the camera. The <strong>storage saver</strong> keeps a smaller AVIF or AV1 copy instead, after a grace period, and usually looks the same at a fraction of the size.</p>
    <p><strong><LockSimple size={13} /> Encrypted</strong> libraries are scrambled on disk and open only with the server’s key file. You’ll be shown how to back that file up a couple of steps from now. Unencrypted libraries are ordinary files any backup tool can read.</p>
    <p>A <strong>Locked Folder</strong>, inside any library, holds photos behind a passphrase of its own, and is always encrypted.</p>
  </Learn>
</Step>

<style>
  .create { display: grid; gap: 14px; padding: 18px; border-radius: var(--r-l); border: 1px solid var(--line); background: var(--surface); animation: fade-up var(--t-slow) var(--ease-out); max-width: 620px; }
  .others { max-width: 980px; }
  /* The admin sections bring their own headings; inside the guide they sit as they are. */
  :global(.setup .learn .videos) { gap: 12px; }
  .s-section :global(.models > header) { display: none; }
  /* Eight models stacked would be a wall; side by side they read at a glance. */
  .s-section :global(.models > ul) { grid-template-columns: repeat(auto-fill, minmax(min(100%, 280px), 1fr)); }
  p :global(svg) { vertical-align: -2px; }
</style>
