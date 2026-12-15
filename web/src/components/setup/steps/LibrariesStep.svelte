<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import Book from "phosphor-svelte/lib/Book";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Books from "phosphor-svelte/lib/Books";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import Folder from "phosphor-svelte/lib/Folder";
  import FolderOpen from "phosphor-svelte/lib/FolderOpen";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import Plus from "phosphor-svelte/lib/Plus";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import Stack from "phosphor-svelte/lib/Stack";
  import Television from "phosphor-svelte/lib/Television";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import X from "phosphor-svelte/lib/X";
  import { CreateLibraryStore, UpdateLibraryConfigStore } from "$houdini";
  import { splitList } from "$lib/format.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt } from "$lib/ui.svelte.js";
  import FolderBrowser from "$components/admin/FolderBrowser.svelte";
  import Select from "$components/ui/Select.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  /**
   * Adding libraries: what one holds, where it lives, what it's called. Each
   * starts scanning as soon as it's added; `scans` is the guide's ScanWatch.
   * Photos kept by people are set up on the next steps, not here.
   */
  let { scans, setNav: claimed } = $props();
  // Kept from mount: read later, the prop would hand out the next step's setter.
  const setNav = untrack(() => claimed);

  const KINDS = [
    { value: "MOVIES", label: "Films", name: "Films", hint: "One folder or file each", icon: FilmStrip },
    { value: "SHOWS", label: "TV shows", name: "TV Shows", hint: "Series, sorted into seasons", icon: Television },
    { value: "MUSIC", label: "Music", name: "Music", hint: "Artists, albums and tracks", icon: MusicNotes },
    { value: "BOOKS", label: "Books", name: "Books", hint: "EPUB, PDF and comics", icon: Book },
    { value: "AUDIOBOOKS", label: "Audiobooks", name: "Audiobooks", hint: "One folder per book", icon: BookOpen },
    { value: "MIXED", label: "A bit of everything", name: "Media", hint: "NoFlex sorts out each title", icon: Stack },
  ];
  const KIND_ICON = Object.fromEntries(KINDS.map((kind) => [kind.value, kind.icon]));
  const SCHEDULES = [
    { value: "DISABLED", label: "Never — watching is enough" },
    { value: "HOURLY", label: "Every hour" },
    { value: "DAILY", label: "Daily" },
    { value: "WEEKLY", label: "Weekly" },
  ];

  const createLibrary = new CreateLibraryStore();
  const updateConfig = new UpdateLibraryConfigStore();

  let libraries = $derived(app.libraries.filter((library) => library.kind !== "PHOTOS"));
  // Straight into adding one when there's nothing yet.
  let stage = $state(app.libraries.length ? "list" : "kind");
  let draft = $state(blank());
  function blank() { return { kind: null, folders: [], name: "", languages: "", watch: true, schedule: "DAILY" }; }

  function begin() { draft = blank(); stage = "kind"; }
  function choose(kind) {
    if (!draft.name || draft.name === draft.kind?.name) draft.name = kind.name;
    draft.kind = kind;
    stage = "folders";
  }
  const addFolder = (path) => { if (!draft.folders.includes(path)) draft.folders = [...draft.folders, path]; };
  const dropFolder = (path) => { draft.folders = draft.folders.filter((folder) => folder !== path); };

  async function create() {
    const name = draft.name.trim();
    const library = (await attempt(() => createLibrary.mutate({ name, kind: draft.kind.value, paths: draft.folders }), `“${name}” added; scanning`))?.data.createLibrary;
    if (!library) return true;
    // The library stands even if these fail; Administration can finish them.
    await attempt(() => updateConfig.mutate({ id: library.id, languages: splitList(draft.languages), watch: draft.watch, schedule: draft.schedule }));
    scans.start(library.id);
    stage = "list";
    return true;
  }

  $effect(() => {
    // Skipping stays open throughout: nobody should need media at hand to get past this.
    if (stage === "list") setNav({ label: libraries.length ? "Continue" : "Continue without media", disabled: false, skip: false, action: null });
    else if (stage === "kind") setNav({ label: "Choose what it holds", disabled: true, skip: true, action: null });
    else if (stage === "folders") setNav({ label: "Continue", disabled: !draft.folders.length, skip: true, action: async () => { stage = "name"; return true; } });
    else setNav({ label: "Add and scan", disabled: !draft.name.trim(), skip: true, action: create });
  });

  function status(library) {
    const scan = scans.byLibrary[library.id];
    if (!scan) return { tone: "", text: "Checking…" };
    if (scan.state === "RUNNING") return { tone: "busy", text: scan.summary?.added ? `Scanning · ${scan.summary.added} found` : "Scanning…" };
    if (scan.state === "FAILED") return { tone: "bad", text: scan.error ?? "The scan failed" };
    if (scan.state === "COMPLETED") {
      const added = scan.summary?.added ?? 0;
      return added ? { tone: "ok", text: `${added} ${added === 1 ? "title" : "titles"} found` } : { tone: "warn", text: "Nothing found yet: check the folders hold media" };
    }
    return { tone: "", text: "Up to date" };
  }

  const TITLES = {
    list: { eyebrow: "Bring it in", title: "Your libraries", lead: "A library is a set of folders holding one kind of media. Add one for each kind you keep; films and shows usually live apart. Scanning starts at once and carries on while you finish setting up." },
    kind: { eyebrow: "New library", title: "What’s in it?", lead: "Pick the closest fit. It decides how titles are matched and how they’re laid out." },
    folders: { eyebrow: "New library", title: "Where is it on the server?", lead: "Browse the server’s folders (not this computer’s) and add each one that holds this media." },
    name: { eyebrow: "New library", title: "What should it be called?", lead: "This is what everyone sees in the navigation." },
  };
  let heading = $derived(TITLES[stage]);
</script>

<Step eyebrow={heading.eyebrow} title={heading.title} lead={heading.lead}>
  {#if stage === "list"}
    {#if libraries.length}
      <ul class="libraries">
        {#each libraries as library, index (library.id)}
          {@const Glyph = KIND_ICON[library.kind] ?? Books}
          {@const shown = status(library)}
          <li class="s-card" style:--i={index}>
            <span class="s-icon" class:on={shown.tone === "busy"} class:ok={shown.tone === "ok"}><Glyph size={19} /></span>
            <span class="what"><strong>{library.name}</strong><small class="mono">{library.paths.length === 1 ? library.paths[0] : `${library.paths.length} folders`}</small></span>
            <span class="s-status {shown.tone}">
              {#if shown.tone === "busy"}<span class="spinner sm"></span>{:else if shown.tone === "ok"}<CheckCircle size={15} weight="fill" />{:else if shown.tone === "bad" || shown.tone === "warn"}<WarningCircle size={15} />{/if}
              {shown.text}
            </span>
          </li>
        {/each}
      </ul>
      <button class="btn add" onclick={begin}><Plus size={16} />Add another library</button>
    {:else}
      <div class="empty">
        <span class="s-icon"><FolderOpen size={22} /></span>
        <p>No libraries yet. You can add them now, or later from Administration → Libraries.</p>
        <button class="btn primary" onclick={begin}><Plus size={16} />Add a library</button>
      </div>
    {/if}

    <Learn title="How to lay out your folders">
      {#snippet figure()}
        <pre class="tree"><span>Films/</span>
  Dune (2021)/Dune (2021).mkv
  Heat (1995).mkv
<span>TV Shows/</span>
  Andor/Season 01/Andor - S01E01.mkv
<span>Music/</span>
  Artist/Album (Year)/01 - Track.flac</pre>
      {/snippet}
      <p>NoFlex works with folders as most people already keep them. A film named with its year, and episodes named with their season and number, match almost every time.</p>
      <p>A library <strong>watches its folders</strong>, so new files appear within moments. A <strong>full rescan</strong> on a schedule catches what watching can miss, like changes on a network share.</p>
      <p>Editions and versions are understood: <strong>“Blade Runner (1982) - Final Cut.mkv”</strong> becomes an edition of one film, and a 4K and a 1080p copy become versions of it, not two titles.</p>
    </Learn>
  {:else if stage === "kind"}
    <div class="kinds">
      {#each KINDS as kind, index (kind.value)}
        {@const Glyph = kind.icon}
        <button type="button" class="kind" class:on={draft.kind?.value === kind.value} style:--i={index} onclick={() => choose(kind)}>
          <span class="face">
            <span class="s-icon on"><Glyph size={22} /></span>
            <strong>{kind.label}</strong>
            <small>{kind.hint}</small>
          </span>
        </button>
      {/each}
    </div>
    <p class="s-sub">Photos people keep for themselves are set up a couple of steps from now.</p>
    {#if libraries.length}<button class="btn ghost back" onclick={() => (stage = "list")}><ArrowLeft size={16} />Back to your libraries</button>{/if}
  {:else if stage === "folders"}
    <FolderBrowser chosen={draft.folders} onpick={addFolder} />
    {#if draft.folders.length}
      <ul class="chosen" aria-label="Folders in this library">
        {#each draft.folders as folder (folder)}
          <li><Folder size={15} weight="fill" /><code>{folder}</code><button type="button" class="icon-btn sm" onclick={() => dropFolder(folder)} aria-label="Remove {folder}"><X size={14} /></button></li>
        {/each}
      </ul>
    {/if}
    <button class="btn ghost back" onclick={() => (stage = "kind")}><ArrowLeft size={16} />{draft.kind.label}: choose again</button>
  {:else}
    <label class="field">Name<input bind:value={draft.name} required autocomplete="off" /></label>
    <dl class="recap">
      <div><dt>Holds</dt><dd>{draft.kind.label}</dd></div>
      <div><dt>{draft.folders.length === 1 ? "Folder" : "Folders"}</dt><dd>{#each draft.folders as folder}<code>{folder}</code>{/each}</dd></div>
    </dl>
    <Learn title="Scanning and languages" icon={SlidersHorizontal} controls>
      <label class="s-toggle"><input type="checkbox" class="switch" bind:checked={draft.watch} /><span><strong>Watch the folders</strong><small>Pick up new and changed files as they happen.</small></span></label>
      <label class="field">Full rescans<Select bind:value={draft.schedule} items={SCHEDULES} label="Full rescans" /><small>A safety net for changes watching can miss, like network shares.</small></label>
      <label class="field">Preferred languages<input bind:value={draft.languages} placeholder="en, ja" spellcheck="false" autocomplete="off" /><small>For titles and synopses, most preferred first. Empty uses each source’s default.</small></label>
    </Learn>
    <button class="btn ghost back" onclick={() => (stage = "folders")}><ArrowLeft size={16} />Back to folders</button>
  {/if}
</Step>

<style>
  .libraries { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  .libraries li { display: flex; flex-direction: row; align-items: center; gap: 14px; padding: 14px 16px; animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(var(--i) * var(--stagger-step)); }
  .what { display: grid; flex: 1; min-width: 0; }
  .what strong { font-weight: 600; }
  .what small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .mono { font-family: ui-monospace, "SF Mono", Menlo, monospace; }
  .add, .back { justify-self: start; }
  .empty { display: grid; justify-items: start; gap: 12px; padding: 22px; border-radius: var(--r-l); border: 1px dashed var(--line-strong); }
  .empty p { color: var(--text-2); }
  .tree { margin: 0; padding: 12px 14px; border-radius: var(--r); background: var(--bg); color: var(--text-3); font-size: 0.8rem; line-height: 1.6; overflow-x: auto; }
  .tree span { color: var(--accent); }
  .kinds { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 170px), 1fr)); gap: 10px; }
  /* The button is what's hit and never moves, so a release near its edge still lands; its face lifts and sinks. */
  .kind { display: grid; text-align: left; outline: none; animation: fade-up var(--t-slow) var(--ease-out) both; animation-delay: calc(var(--i) * 40ms); }
  .kind .face { display: grid; justify-items: start; align-content: start; gap: 6px; padding: 18px; border: 1px solid var(--line); border-radius: var(--r-l); background: var(--surface); transition: border-color var(--t), background var(--t), transform var(--t-release) var(--ease-spring); }
  .kind:hover .face, .kind:focus-visible .face { border-color: var(--line-strong); background: var(--surface-2); transform: translateY(var(--lift)); }
  .kind:focus-visible .face { box-shadow: 0 0 0 2px var(--focus); }
  .kind:active .face { transform: scale(var(--press)); transition-duration: var(--t-press); }
  .kind.on .face { border-color: var(--accent); }
  .kind .s-icon { margin-bottom: 8px; }
  .kind strong { font-size: 0.98rem; font-weight: 650; }
  .kind small { color: var(--text-3); font-size: 0.82rem; }
  .chosen { display: grid; gap: 4px; margin: 0; padding: 0; list-style: none; }
  .chosen li { display: flex; align-items: center; gap: 8px; padding: 4px 4px 4px 10px; border-radius: var(--r-s); background: var(--accent-soft); color: var(--accent); animation: fade-up var(--t) var(--ease-out); }
  .chosen code { flex: 1; min-width: 0; overflow-wrap: anywhere; color: var(--text); }
  .recap { display: grid; gap: 12px; margin: 0; }
  dt { font-size: 0.72rem; letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-3); margin-bottom: 4px; }
  dd { display: grid; gap: 4px; margin: 0; font-size: 0.92rem; font-weight: 550; }
  dd code { overflow-wrap: anywhere; color: var(--text-2); }
  @media (max-width: 560px) { .libraries li { flex-wrap: wrap; } .libraries .s-status { flex-basis: 100%; padding-left: 54px; } }
</style>
