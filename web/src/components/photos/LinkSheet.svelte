<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Copy from "phosphor-svelte/lib/Copy";
  import LinkSimple from "phosphor-svelte/lib/LinkSimple";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import Trash from "phosphor-svelte/lib/Trash";
  import { CreatePhotoShareLinkStore, DeletePhotoShareLinkStore, SetPhotoShareLinkCommentsStore, UpdatePhotoShareLinkStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { attempt, confirmAction, toast } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Select from "$components/ui/Select.svelte";

  /**
   * Public links to an album (`albumId`, with its existing `links`) or to
   * photos of the viewer's own (`ids`). `onchanged()` follows any change.
   */
  let { open = $bindable(false), albumId = null, ids = [], links = [], onchanged = null } = $props();

  const EXPIRY = [
    { value: "never", label: "Never" },
    { value: "1", label: "In a day" },
    { value: "7", label: "In a week" },
    { value: "30", label: "In 30 days" },
  ];

  let form = $state({ title: "", expiry: "never", password: "", download: false });
  let made = $state(null);
  let busy = $state(false);
  $effect(() => {
    if (!open) return;
    form = { title: "", expiry: "never", password: "", download: false };
    made = null;
  });

  const urlOf = (link) => `${location.origin}/s/${link.token}`;
  async function copy(link) {
    try {
      await navigator.clipboard.writeText(urlOf(link));
      toast("Link copied", "success");
    } catch {
      toast("Couldn’t copy; select the link and copy it yourself.", "error");
    }
  }

  async function create(event) {
    event.preventDefault();
    busy = true;
    const expiresAt = form.expiry === "never" ? null : new Date(Date.now() + Number(form.expiry) * 86_400_000).toISOString();
    const input = albumId
      ? { albumId, expiresAt, password: form.password || null, allowDownload: form.download }
      : { workIds: ids, title: form.title.trim() || null, expiresAt, password: form.password || null, allowDownload: form.download };
    const link = await attempt(async () => (await request(new CreatePhotoShareLinkStore(), { input })).createPhotoShareLink);
    busy = false;
    if (!link) return;
    made = link;
    onchanged?.();
    void copy(link);
  }

  async function setDownload(link, allow) {
    const done = await attempt(() => request(new UpdatePhotoShareLinkStore(), { id: link.id, input: { expiresAt: link.expiresAt, allowDownload: allow } }));
    if (done) onchanged?.();
  }

  async function setComments(link, show) {
    const done = await attempt(() => request(new SetPhotoShareLinkCommentsStore(), { id: link.id, show }), show ? "Comments show on the link, with names" : "Comments are hidden from the link");
    if (done) onchanged?.();
  }

  async function remove(link) {
    if (!(await confirmAction({ title: "Delete this link?", message: "Anyone who has it can’t open it any more. A new link has a new address.", confirmLabel: "Delete link", danger: true }))) return;
    const done = await attempt(() => request(new DeletePhotoShareLinkStore(), { id: link.id }), "Link deleted");
    if (done) { if (made?.id === link.id) made = null; onchanged?.(); }
  }

  const when = (value) => new Date(value).toLocaleDateString(undefined, { dateStyle: "medium" });
  let shown = $derived(albumId ? links : made ? [made] : []);
</script>

<Dialog bind:open title={albumId ? "Share by link" : "Share these by link"} description="Anyone with a link sees what it shows, signed in or not. It never shows where a photo was taken, and never offers originals." variant="sheet" width={480}>
  {#if !made}
    <form class="form" onsubmit={create}>
      {#if !albumId}
        <p class="what"><LinkSimple size={16} />{ids.length} {ids.length === 1 ? "photo" : "photos"}</p>
        <label class="field">Title<input bind:value={form.title} maxlength="200" placeholder="Shared photos" /></label>
      {/if}
      <div class="field">Expires<Select bind:value={form.expiry} items={EXPIRY} label="Expires" /></div>
      <label class="field">Password<input type="password" bind:value={form.password} autocomplete="new-password" placeholder="None" /><small>Asked for before anything shows. It can’t be changed later.</small></label>
      <label class="check"><input type="checkbox" bind:checked={form.download} />Let people save the pictures</label>
      <button class="btn primary" disabled={busy}>{#if busy}<span class="spinner sm"></span>{/if}Create link</button>
    </form>
  {/if}

  {#if shown.length}
    <ul class="links" aria-label="Links">
      {#each shown as link (link.id)}
        <li>
          <div class="url">
            <input class="input" readonly value={urlOf(link)} aria-label="Link" onfocus={(event) => event.currentTarget.select()} />
            <button class="icon-btn" type="button" aria-label="Copy the link" onclick={() => copy(link)}><Copy /></button>
          </div>
          <div class="meta">
            <Chip label={link.expiresAt ? `Until ${when(link.expiresAt)}` : "No expiry"} />
            {#if link.hasPassword}<Chip label="Password" icon={LockSimple} />{/if}
            <label class="check small"><input type="checkbox" checked={link.allowDownload} onchange={(event) => setDownload(link, event.currentTarget.checked)} />Saving allowed</label>
            {#if link.albumId}<label class="check small" title="Shows the album’s comments, with their authors’ names, to whoever opens the link"><input type="checkbox" checked={link.showComments} onchange={(event) => setComments(link, event.currentTarget.checked)} />Comments shown</label>{/if}
            <span class="spacer"></span>
            <button class="icon-btn sm" type="button" aria-label="Delete the link" onclick={() => remove(link)}><Trash size={17} /></button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</Dialog>

<style>
  .form { display: grid; gap: 16px; }
  .what { display: flex; align-items: center; gap: 8px; color: var(--text-2); font-size: 0.9rem; }
  .links { list-style: none; margin: 22px 0 0; padding: 0; display: grid; gap: 14px; }
  .links li { display: grid; gap: 10px; padding: 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .url { display: flex; gap: 6px; align-items: center; }
  .url input { flex: 1; min-width: 0; font-size: 0.82rem; }
  .meta { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .spacer { flex: 1; }
  .check.small { font-size: 0.82rem; }
</style>
