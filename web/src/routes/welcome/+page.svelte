<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import ArrowRight from "phosphor-svelte/lib/ArrowRight";
  import Book from "phosphor-svelte/lib/Book";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Books from "phosphor-svelte/lib/Books";
  import CaretDown from "phosphor-svelte/lib/CaretDown";
  import Check from "phosphor-svelte/lib/Check";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import GearSix from "phosphor-svelte/lib/GearSix";
  import Folder from "phosphor-svelte/lib/Folder";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import Plus from "phosphor-svelte/lib/Plus";
  import Stack from "phosphor-svelte/lib/Stack";
  import Television from "phosphor-svelte/lib/Television";
  import WarningCircle from "phosphor-svelte/lib/WarningCircle";
  import X from "phosphor-svelte/lib/X";
  import { untrack } from "svelte";
  import { goto } from "$app/navigation";
  import { CreateLibraryStore, UpdateLibraryConfigStore } from "$houdini";
  import { splitList } from "$lib/format.js";
  import { ScanWatch } from "$lib/scans.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { attempt, toast } from "$lib/ui.svelte.js";
  import BrandMark from "$components/BrandMark.svelte";
  import FolderBrowser from "$components/admin/FolderBrowser.svelte";
  import StorageFolders from "$components/admin/StorageFolders.svelte";
  import ArtWall from "$components/onboarding/ArtWall.svelte";
  import Select from "$components/ui/Select.svelte";

  const KINDS = [
    { value: "MOVIES", label: "Movies", name: "Movies", hint: "Films, one folder or file each", icon: FilmStrip },
    { value: "SHOWS", label: "TV shows", name: "TV Shows", hint: "Series, sorted into seasons", icon: Television },
    { value: "MUSIC", label: "Music", name: "Music", hint: "Artists, albums and tracks", icon: MusicNotes },
    { value: "BOOKS", label: "Books", name: "Books", hint: "EPUB, PDF and comics, one folder each", icon: Book },
    { value: "AUDIOBOOKS", label: "Audiobooks", name: "Audiobooks", hint: "Recordings, one folder per book", icon: BookOpen },
    { value: "PHOTOS", label: "Photos", name: "Photos", hint: "Pictures and home videos", icon: ImageIcon },
    { value: "MIXED", label: "A bit of everything", name: "Media", hint: "NoFlex sorts out each title", icon: Stack },
  ];
  const KIND_ICON = Object.fromEntries(KINDS.map((kind) => [kind.value, kind.icon]));
  const SCHEDULES = [
    { value: "DISABLED", label: "Never — watching is enough" },
    { value: "HOURLY", label: "Every hour" },
    { value: "DAILY", label: "Daily" },
    { value: "WEEKLY", label: "Weekly" },
  ];
  const STEPS = [
    { key: "kind", label: "What it holds" },
    { key: "folders", label: "Where it lives" },
    { key: "name", label: "What to call it" },
    { key: "libraries", label: "Scan and watch" },
  ];

  const createLibrary = new CreateLibraryStore();
  const updateConfig = new UpdateLibraryConfigStore();
  const scans = new ScanWatch((libraryId, scan) => {
    if (scan.state !== "FAILED") return;
    const name = app.libraries.find((library) => library.id === libraryId)?.name ?? "A library";
    toast(`Scan of ${name} failed: ${scan.error ?? "unknown error"}`, "error");
  });

  let stage = $state(untrack(() => (app.libraries.length ? "libraries" : "intro")));
  let draft = $state(blank());
  let saving = $state(false);
  let advanced = $state(false);

  function blank() {
    return { kind: null, folders: [], name: "", languages: "", watch: true, schedule: "DAILY" };
  }

  $effect(() => { if (!app.viewer.isAdmin) goto("/", { replaceState: true }); });

  $effect(() => {
    const unread = app.libraries.filter((library) => !(library.id in untrack(() => scans.byLibrary)));
    for (const library of unread) scans.read(library.id);
  });
  let anyRunning = $derived(scans.running.length > 0);
  $effect(() => { if (anyRunning) return scans.follow(); });

  function begin() {
    draft = blank();
    advanced = false;
    stage = "kind";
  }

  function choose(kind) {
    if (!draft.name || draft.name === draft.kind?.name) draft.name = kind.name;
    draft.kind = kind;
    stage = "folders";
  }

  const addFolder = (path) => { if (!draft.folders.includes(path)) draft.folders = [...draft.folders, path]; };
  const dropFolder = (path) => { draft.folders = draft.folders.filter((folder) => folder !== path); };

  async function create(event) {
    event.preventDefault();
    saving = true;
    const name = draft.name.trim();
    const library = (await attempt(() => createLibrary.mutate({ name, kind: draft.kind.value, paths: draft.folders }), `“${name}” added`))?.data.createLibrary;
    if (library) {
      // The library stands even if these fail; Administration can finish them.
      await attempt(() => updateConfig.mutate({ id: library.id, languages: splitList(draft.languages), watch: draft.watch, schedule: draft.schedule }));
      scans.start(library.id);
      stage = "libraries";
    }
    saving = false;
  }

  let step = $derived(STEPS.findIndex((each) => each.key === stage));
  let libraries = $derived(app.libraries);
  let found = $derived(libraries.reduce((sum, library) => sum + (scans.byLibrary[library.id]?.summary?.added ?? 0), 0));

  function status(library) {
    const scan = scans.byLibrary[library.id];
    if (!scan) return { tone: "idle", text: "Checking…" };
    if (scan.state === "RUNNING") return { tone: "running", text: "Scanning…" };
    if (scan.state === "FAILED") return { tone: "failed", text: scan.error ?? "The scan failed" };
    if (scan.state === "COMPLETED") {
      const added = scan.summary?.added ?? 0;
      return added ? { tone: "done", text: `${added} ${added === 1 ? "title" : "titles"} found` } : { tone: "empty", text: "Nothing found yet — check the folders hold media" };
    }
    return { tone: "idle", text: "Not scanning right now" };
  }
</script>

<svelte:head><title>Add your media · NoFlex</title></svelte:head>

<main class="welcome" id="main">
  <ArtWall />

  <section class="intro">
    <span class="brand"><BrandMark size={36} />NoFlex</span>
    <h1>Now, your media.<br /><em>Bring it all in.</em></h1>
    <p>Tell NoFlex what you have and where it lives on the server. It finds the titles, artwork and details on its own.</p>
    <ol class="stepper" aria-label="Setting up a library">
      {#each STEPS as each, index (each.key)}
        <li class:now={index === step} class:done={step > index}>
          <span class="mark">{#if step > index}<Check size={13} weight="bold" />{:else}{index + 1}{/if}</span>{each.label}
        </li>
      {/each}
    </ol>
  </section>

  <div class="panel-glass">
    {#key stage}
      <div class="stage">
        {#if stage === "intro"}
          <p class="eyebrow">Welcome, {app.viewer.name}</p>
          <h2>Your server is ready.</h2>
          <p class="lead">A library is a set of folders holding one kind of media. Add one for each kind you keep — films and shows usually live apart — and NoFlex keeps them up to date as files come and go.</p>
          <div class="actions column">
            <button class="btn primary lg" onclick={begin}><Plus size={18} />Add a library</button>
            <a class="btn ghost" href="/">Skip for now</a>
          </div>
          <button class="advanced-link" onclick={() => (stage = "storage")}><GearSix size={15} />Advanced: choose where NoFlex keeps its data</button>
        {:else if stage === "storage"}
          <p class="eyebrow">Advanced</p>
          <h2>Where NoFlex keeps its data</h2>
          <p class="lead">The defaults suit most servers. Move them to put the database on a disk that’s backed up, or transcodes on a fast one with room.</p>
          <StorageFolders fresh />
          <div class="actions">
            <button class="btn ghost" onclick={() => (stage = libraries.length ? "libraries" : "intro")}><ArrowLeft size={16} />Back</button>
          </div>
        {:else if stage === "kind"}
          <p class="eyebrow">Step 1 of 3</p>
          <h2>What’s in this library?</h2>
          <p class="lead">Pick the closest fit. It decides how titles are matched and laid out.</p>
          <div class="kinds">
            {#each KINDS as kind, index (kind.value)}
              {@const Glyph = kind.icon}
              <button type="button" class="kind" class:on={draft.kind?.value === kind.value} style:--i={index} onclick={() => choose(kind)}>
                <span class="glyph"><Glyph size={22} /></span>
                <strong>{kind.label}</strong>
                <small>{kind.hint}</small>
              </button>
            {/each}
          </div>
          <div class="actions">
            <button class="btn ghost" onclick={() => (stage = libraries.length ? "libraries" : "intro")}><ArrowLeft size={16} />Back</button>
          </div>
        {:else if stage === "folders"}
          <p class="eyebrow">Step 2 of 3 · {draft.kind.label}</p>
          <h2>Where is it on the server?</h2>
          <p class="lead">Browse the server’s folders — not this computer’s — and add each one that holds this media.</p>
          <FolderBrowser chosen={draft.folders} onpick={addFolder} />
          {#if draft.folders.length}
            <ul class="chosen" aria-label="Folders in this library">
              {#each draft.folders as folder (folder)}
                <li><Folder size={15} weight="fill" /><code>{folder}</code><button type="button" class="icon-btn sm" onclick={() => dropFolder(folder)} aria-label="Remove {folder}"><X size={14} /></button></li>
              {/each}
            </ul>
          {/if}
          <div class="actions">
            <button class="btn ghost" onclick={() => (stage = "kind")}><ArrowLeft size={16} />Back</button>
            <button class="btn primary" disabled={!draft.folders.length} onclick={() => (stage = "name")}>Continue<ArrowRight size={16} /></button>
          </div>
        {:else if stage === "name"}
          <form class="form" onsubmit={create}>
            <p class="eyebrow">Step 3 of 3</p>
            <h2>What should it be called?</h2>
            <p class="lead">This is what everyone sees in the navigation.</p>
            <label class="field">Name<input bind:value={draft.name} required autocomplete="off" /></label>
            <dl class="recap">
              <div><dt>Holds</dt><dd>{draft.kind.label}</dd></div>
              <div><dt>{draft.folders.length === 1 ? "Folder" : "Folders"}</dt><dd>{#each draft.folders as folder}<code>{folder}</code>{/each}</dd></div>
            </dl>
            <div class="advanced" class:open={advanced}>
              <button type="button" class="toggle" aria-expanded={advanced} onclick={() => (advanced = !advanced)}><CaretDown size={14} />Advanced</button>
              {#if advanced}
                <div class="more">
                  <label class="switch-row"><input type="checkbox" class="switch" bind:checked={draft.watch} /><span><strong>Watch the folders</strong><small>Pick up new and changed files as they happen.</small></span></label>
                  <label class="field">Full rescans<Select bind:value={draft.schedule} items={SCHEDULES} label="Full rescans" /><small>A safety net for changes watching can miss, like network shares.</small></label>
                  <label class="field">Preferred languages<input bind:value={draft.languages} placeholder="en, ja" spellcheck="false" autocomplete="off" /><small>For titles and synopses: BCP-47 tags, most preferred first. Empty uses each provider’s default.</small></label>
                  <p class="later">Metadata providers, artwork, exclusions and more are in Administration → Libraries.</p>
                </div>
              {/if}
            </div>
            <div class="actions">
              <button type="button" class="btn ghost" onclick={() => (stage = "folders")}><ArrowLeft size={16} />Back</button>
              <button class="btn primary" disabled={saving || !draft.name.trim()}>{#if saving}<span class="spinner sm"></span>{/if}Add and scan</button>
            </div>
          </form>
        {:else}
          <p class="eyebrow">{anyRunning ? "Scanning" : found ? "Ready" : "Your libraries"}</p>
          <h2>{anyRunning ? "Finding your titles…" : found ? "You’re all set." : "Your libraries"}</h2>
          <p class="lead">{anyRunning ? "Scanning carries on in the background. Start watching whenever you like — titles appear as they’re found." : "Add another library for each other kind of media, or head home."}</p>
          <ul class="libraries">
            {#each libraries as library (library.id)}
              {@const Glyph = KIND_ICON[library.kind] ?? Books}
              {@const shown = status(library)}
              <li class={shown.tone}>
                <span class="glyph"><Glyph size={19} /></span>
                <span class="what"><strong>{library.name}</strong><small>{library.paths.length === 1 ? library.paths[0] : `${library.paths.length} folders`}</small></span>
                <span class="state">
                  {#if shown.tone === "running"}<span class="spinner sm"></span>{:else if shown.tone === "done"}<CheckCircle size={16} weight="fill" />{:else if shown.tone === "failed" || shown.tone === "empty"}<WarningCircle size={16} />{/if}
                  {shown.text}
                </span>
              </li>
            {/each}
          </ul>
          <div class="actions">
            <button class="btn" onclick={begin}><Plus size={16} />Add another library</button>
            <a class="btn primary" href="/">Start watching<ArrowRight size={16} /></a>
          </div>
          <button class="advanced-link" onclick={() => (stage = "storage")}><GearSix size={15} />Advanced: choose where NoFlex keeps its data</button>
        {/if}
      </div>
    {/key}
  </div>
</main>

<style>
  .welcome { position: relative; min-height: 100dvh; display: grid; grid-template-columns: minmax(0, 1fr) minmax(360px, 600px); align-items: center; gap: clamp(32px, 6vw, 96px); padding: 48px clamp(20px, 6vw, 110px); overflow: hidden; isolation: isolate; }
  .intro { max-width: 620px; }
  .brand { display: inline-flex; align-items: center; gap: 12px; font-size: 1.3rem; font-weight: 750; letter-spacing: -0.03em; margin-bottom: clamp(32px, 8vh, 72px); }
  h1 { font-size: clamp(2.2rem, 4.3vw, 3.9rem); font-weight: 700; letter-spacing: -0.045em; line-height: 1.04; }
  h1 em { font-style: normal; color: transparent; background: linear-gradient(100deg, var(--accent), #8de2c5 60%, #9fb8ff); -webkit-background-clip: text; background-clip: text; }
  .intro > p { margin-top: 22px; font-size: 1.08rem; color: var(--text-2); max-width: 480px; }
  .stepper { display: grid; gap: 4px; margin: 36px 0 0; padding: 0; list-style: none; }
  .stepper li { display: flex; align-items: center; gap: 12px; padding: 6px 0; color: var(--text-3); font-size: 0.92rem; font-weight: 550; transition: color var(--t) var(--ease-out); }
  .stepper .mark { display: grid; place-items: center; width: 26px; height: 26px; border-radius: 50%; border: 1px solid var(--line-strong); font-size: 0.78rem; transition: background var(--t) var(--ease-out), color var(--t), border-color var(--t); }
  .stepper li.now { color: var(--text); }
  .stepper li.now .mark { border-color: var(--accent); color: var(--accent); }
  .stepper li.done { color: var(--text-2); }
  .stepper li.done .mark { background: var(--accent); border-color: var(--accent); color: var(--accent-ink); }
  .panel-glass { padding: 34px; border-radius: 28px; background: rgb(16 18 23 / 0.78); backdrop-filter: blur(28px) saturate(1.5); border: 1px solid var(--line-strong); box-shadow: var(--shadow-3); animation: rise 700ms var(--ease-out) both 120ms; min-width: 0; }
  @keyframes rise { from { opacity: 0; transform: translateY(18px) scale(0.98); } }
  .stage { display: grid; grid-template-columns: minmax(0, 1fr); gap: 16px; animation: step-in 320ms var(--ease-out); }
  @keyframes step-in { from { opacity: 0; transform: translateX(14px); } }
  h2 { font-size: 1.6rem; margin-top: -8px; letter-spacing: -0.02em; }
  .lead { color: var(--text-2); font-size: 0.95rem; margin-top: -6px; }
  .actions { display: flex; flex-wrap: wrap; gap: 10px; justify-content: space-between; margin-top: 6px; }
  .actions.column { display: grid; justify-content: stretch; }
  .advanced-link { display: inline-flex; align-items: center; justify-self: center; gap: 8px; padding: 4px 6px; border: 0; background: none; color: var(--text-3); font: inherit; font-size: 0.84rem; cursor: pointer; transition: color var(--t); }
  .advanced-link:hover, .advanced-link:focus-visible { color: var(--text); }
  .kinds { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 140px), 1fr)); gap: 10px; }
  .kind { display: grid; justify-items: start; gap: 4px; padding: 16px; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); color: var(--text); font: inherit; text-align: left; cursor: pointer; animation: fade-up 420ms var(--ease-out) both; animation-delay: calc(var(--i) * 40ms); transition: border-color var(--t), background var(--t), transform var(--t) var(--ease-spring); }
  .kind:hover, .kind:focus-visible { border-color: var(--line-strong); background: var(--surface-2); transform: translateY(-2px); outline: none; }
  .kind:active { transform: translateY(0) scale(0.98); }
  .kind.on { border-color: var(--accent); }
  .kind .glyph { display: grid; place-items: center; width: 40px; height: 40px; margin-bottom: 8px; border-radius: 12px; background: var(--accent-soft); color: var(--accent); }
  .kind strong { font-size: 0.95rem; font-weight: 600; }
  .kind small { color: var(--text-3); font-size: 0.8rem; }
  .chosen { display: grid; gap: 4px; margin: 0; padding: 0; list-style: none; }
  .chosen li { display: flex; align-items: center; gap: 8px; padding: 4px 4px 4px 10px; border-radius: var(--r-s); background: var(--accent-soft); color: var(--accent); }
  .chosen code { flex: 1; min-width: 0; overflow-wrap: anywhere; color: var(--text); }
  .form { display: grid; gap: 16px; }
  .recap { display: grid; gap: 12px; margin: 0; }
  dt { font-size: 0.72rem; letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-3); margin-bottom: 4px; }
  dd { display: grid; gap: 4px; margin: 0; font-size: 0.9rem; font-weight: 550; }
  dd code { overflow-wrap: anywhere; color: var(--text-2); }
  .advanced { border-top: 1px solid var(--line); padding-top: 10px; }
  .toggle { display: inline-flex; align-items: center; gap: 8px; padding: 6px 0; border: 0; background: none; color: var(--text-2); font: inherit; font-size: 0.88rem; font-weight: 600; cursor: pointer; }
  .toggle:hover { color: var(--text); }
  .toggle :global(svg) { transition: transform var(--t) var(--ease-out); transform: rotate(-90deg); }
  .advanced.open .toggle :global(svg) { transform: none; }
  .more { display: grid; gap: 14px; padding-top: 10px; animation: fade-up 260ms var(--ease-out); }
  .switch-row { display: flex; align-items: center; gap: 12px; cursor: pointer; }
  .switch-row span { display: grid; }
  .switch-row strong { font-size: 0.9rem; font-weight: 600; }
  .switch-row small { color: var(--text-3); font-size: 0.8rem; }
  .later { margin: 0; color: var(--text-3); font-size: 0.82rem; }
  .libraries { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; container-type: inline-size; }
  .libraries li { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 4px 12px; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); animation: fade-up 360ms var(--ease-out) both; }
  .libraries .glyph { display: grid; place-items: center; width: 38px; height: 38px; border-radius: 11px; background: var(--surface-2); color: var(--text-2); flex: none; }
  .libraries .what { display: grid; flex: 1; min-width: 0; }
  .libraries .what strong { font-size: 0.95rem; font-weight: 600; }
  .libraries .what small { color: var(--text-3); font-size: 0.8rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: ui-monospace, "SF Mono", Menlo, monospace; }
  .libraries .state { display: inline-flex; align-items: center; gap: 7px; max-width: 220px; color: var(--text-3); font-size: 0.82rem; text-align: right; }
  /* Narrow, the scan's state goes under the name rather than squeezing beside it. */
  @container (max-width: 480px) {
    .libraries li { grid-template-columns: auto minmax(0, 1fr); }
    .libraries .glyph { grid-row: span 2; align-self: start; }
    .libraries .state { grid-column: 2; max-width: none; text-align: left; }
  }
  .libraries .running .state { color: var(--accent); }
  .libraries .running .glyph { background: var(--accent-soft); color: var(--accent); }
  .libraries .done .state { color: var(--success); }
  .libraries .failed .state, .libraries .empty .state { color: var(--warning, var(--danger)); }
  .libraries .state :global(svg) { flex: none; }
  @media (max-width: 900px) {
    .welcome { grid-template-columns: 1fr; align-content: start; padding: 28px 16px 40px; gap: 24px; }
    .brand { margin-bottom: 18px; }
    .intro > p, .stepper { display: none; }
    h1 { font-size: clamp(2rem, 9vw, 2.8rem); }
    .panel-glass { padding: 22px; border-radius: 22px; }
  }
</style>
