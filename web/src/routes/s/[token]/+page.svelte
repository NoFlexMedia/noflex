<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import LinkBreak from "phosphor-svelte/lib/LinkBreak";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import Play from "phosphor-svelte/lib/Play";
  import { page } from "$app/state";
  import { PublicPhotoShareStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { modal } from "$lib/modal.js";
  import { justify } from "$lib/photos/layout.js";
  import { attachStream, startPhotoStream, stopPhotoStream } from "$lib/photos/stream.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import BrandMark from "$components/BrandMark.svelte";
  import State from "$components/State.svelte";

  // What a public link shows, to anyone holding it: no account, no app
  // around it. The URLs it gets are signed for this link alone.
  let token = $derived(page.params.token);
  let share = $state(null);
  let phase = $state("loading");
  let message = $state("");
  let password = $state("");
  let checking = $state(false);

  async function open(withPassword = null) {
    try {
      const data = await request(new PublicPhotoShareStore(), { token, password: withPassword });
      share = data.publicPhotoShare;
      phase = share ? "shown" : "gone";
    } catch (cause) {
      const codes = cause?.codes ?? [];
      if (codes.includes("SHARE_PASSWORD_REQUIRED")) { phase = "password"; message = ""; }
      else if (codes.includes("SHARE_PASSWORD_WRONG")) { phase = "password"; message = "That isn’t the password."; }
      else if (phase === "password") message = cause.message;
      else { phase = "error"; message = cause.message; }
    }
  }
  $effect(() => { token; phase = "loading"; void open(); });

  async function unlock(event) {
    event.preventDefault();
    checking = true;
    await open(password);
    checking = false;
  }

  // ---- The grid: justified rows, every picture its own shape ----
  let width = $state(0);
  let target = $derived(width >= 1100 ? 240 : width >= 640 ? 180 : 120);
  let layout = $derived(share && width ? justify(share.items, (item) => item.aspectRatio, width, target, 4) : null);

  // ---- One at a time ----
  let viewing = $state(-1);
  let item = $derived(share?.items[viewing] ?? null);
  let previewLoaded = $state(false);
  // Closing hands focus to the tile of the one shown last.
  let lastShown = null;
  $effect(() => { if (item) lastShown = item.id; });
  const tileShown = () => (lastShown ? document.querySelector(`[data-item="${CSS.escape(lastShown)}"]`) : null);
  $effect(() => { viewing; previewLoaded = false; });
  function keydown(event) {
    if (viewing < 0) return;
    if (event.key === "Escape") viewing = -1;
    else if (event.key === "ArrowRight") viewing = Math.min(share.items.length - 1, viewing + 1);
    else if (event.key === "ArrowLeft") viewing = Math.max(0, viewing - 1);
  }
  const when = (value) => new Date(value).toLocaleDateString(undefined, { dateStyle: "long" });

  // A video plays through a session the link opens: a stream the server
  // writes without where it was taken, as the browser decodes it.
  let isVideo = $derived(item?.media === "VIDEO" && Boolean(item.previewUrl));
  let videoWork = $derived(isVideo ? item.id : null);
  let stream = $state(null);
  let streamFailed = $state("");
  let player = $state(null);
  $effect(() => {
    const work = videoWork;
    const shareToken = share?.token;
    stream = null;
    streamFailed = "";
    if (!work || !shareToken) return;
    let live = true;
    let opened = null;
    startPhotoStream(work, { share: shareToken })
      .then((started) => { if (live) stream = opened = started; else stopPhotoStream(started); })
      .catch(() => { if (live) streamFailed = "This video can’t be played right now."; });
    return () => { live = false; stopPhotoStream(opened); };
  });
  $effect(() => {
    if (!player || !stream) return;
    return attachStream(player, stream, (why) => (streamFailed = why));
  });
</script>

<svelte:window onkeydown={keydown} />
<svelte:head>
  <title>{share?.title ?? "Shared photos"} · NoFlex</title>
  <meta name="robots" content="noindex" />
</svelte:head>

<div class="shell">
  <header class="top">
    <BrandMark size={28} />
    <span>Shared with NoFlex</span>
  </header>

  {#if phase === "loading"}
    <main class="content" aria-busy="true"><div class="skeleton title"></div><div class="skeleton grid"></div></main>
  {:else if phase === "password"}
    <main class="content narrow">
      <form class="lock fade-up" onsubmit={unlock}>
        <span class="glyph"><LockSimple size={26} /></span>
        <h1>This link has a password</h1>
        <p>Ask whoever sent it for the password.</p>
        <label class="field">Password<input type="password" bind:value={password} autocomplete="off" required aria-invalid={!!message} /></label>
        {#if message}<p class="error" role="alert">{message}</p>{/if}
        <button class="btn primary" disabled={checking || !password}>{#if checking}<span class="spinner sm"></span>{/if}Open</button>
      </form>
    </main>
  {:else if phase === "gone"}
    <main class="content"><State icon={LinkBreak} title="This link doesn’t open" message="It may have expired, or its owner stopped sharing it." /></main>
  {:else if phase === "error"}
    <main class="content"><State kind="error" title="This couldn’t load" message={message} action={() => open(password || null)} /></main>
  {:else if share}
    <main class="content">
      <div class="head">
        <h1>{share.title}</h1>
        <p>{share.ownerName} · {share.items.length} {share.items.length === 1 ? "item" : "items"}{share.expiresAt ? ` · until ${when(share.expiresAt)}` : ""}</p>
        {#if share.description}<p class="description">{share.description}</p>{/if}
      </div>
      {#if !share.items.length}
        <State title="Nothing here yet" message="There’s nothing in it to show right now." />
      {:else}
        <div class="grid" bind:clientWidth={width} style:height="{layout?.height ?? 0}px">
          {#each layout?.rows ?? [] as row, r (r)}
            {#each row.tiles as tile (tile.item.id)}
              {@const index = share.items.indexOf(tile.item)}
              <button class="tile" type="button" style:top="{row.y}px" style:left="{tile.x}px" style:width="{tile.width}px" style:height="{row.height}px" aria-label={`${tile.item.media === "VIDEO" ? "Video" : "Photo"}, ${when(tile.item.takenAt)}`} data-item={tile.item.id} onclick={() => (viewing = index)} disabled={!tile.item.previewUrl}>
                {#if tile.item.thumbhash}<canvas use:thumbhash={tile.item.thumbhash} aria-hidden="true"></canvas>{/if}
                {#if tile.item.thumbUrl}<img src={tile.item.thumbUrl} alt="" loading="lazy" decoding="async" draggable="false" />{/if}
                {#if tile.item.media === "VIDEO"}<span class="badge" aria-hidden="true"><Play size={14} weight="fill" /></span>{/if}
              </button>
            {/each}
          {/each}
        </div>
      {/if}
      {#if share.comments.length}
        <section class="talk" aria-label="Comments">
          <h2>Comments</h2>
          <ol>
            {#each share.comments as comment, i (i)}
              {@const about = comment.photoId ? share.items.findIndex((each) => each.id === comment.photoId) : -1}
              <li>
                <span class="avatar" aria-hidden="true">{(comment.authorName || "?").slice(0, 1).toUpperCase()}</span>
                <div>
                  <p class="who"><strong>{comment.authorName || "Someone"}</strong> <time datetime={comment.at}>{when(comment.at)}</time></p>
                  {#if about >= 0}
                    {@const photo = share.items[about]}
                    <button class="about" type="button" onclick={() => (viewing = about)} disabled={!photo.previewUrl} aria-label="Show the photo it’s about">
                      {#if photo.thumbhash}<canvas use:thumbhash={photo.thumbhash} aria-hidden="true"></canvas>{/if}
                      {#if photo.thumbUrl}<img src={photo.thumbUrl} alt="" loading="lazy" />{/if}
                    </button>
                  {/if}
                  <p class="body">{comment.body}</p>
                </div>
              </li>
            {/each}
          </ol>
        </section>
      {/if}
    </main>
  {/if}
</div>

{#if item}
  <div class="viewer" role="dialog" aria-modal="true" aria-label={item.media === "VIDEO" ? "Video" : "Photo"} use:modal={{ returnTo: tileShown }}>
    <div class="bar">
      <button class="icon-btn" type="button" aria-label="Back" onclick={() => (viewing = -1)}><ArrowLeft /></button>
      <span class="spacer"></span>
      {#if item.downloadUrl}<a class="icon-btn" href={item.downloadUrl} download aria-label={isVideo ? "Save the video" : "Save"}><DownloadSimple /></a>{/if}
    </div>
    <div class="stage">
      {#if isVideo && streamFailed}
        <figure class="unplayable">
          <img src={item.previewUrl ?? item.thumbUrl} alt="" draggable="false" />
          <figcaption>{streamFailed}</figcaption>
        </figure>
      {:else if isVideo}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video bind:this={player} poster={item.previewUrl ?? item.thumbUrl ?? undefined} controls autoplay playsinline></video>
      {:else}
        {#if item.thumbhash}<canvas use:thumbhash={item.thumbhash} aria-hidden="true"></canvas>{/if}
        {#if item.thumbUrl}<img src={item.thumbUrl} alt="" draggable="false" />{/if}
        {#if item.previewUrl}<img class="preview" class:loaded={previewLoaded} src={item.previewUrl} alt="" draggable="false" onload={() => (previewLoaded = true)} />{/if}
      {/if}
    </div>
    {#if viewing > 0}<button class="nav prev icon-btn" type="button" aria-label="Previous" onclick={() => viewing--}><CaretLeft size={22} /></button>{/if}
    {#if viewing < share.items.length - 1}<button class="nav next icon-btn" type="button" aria-label="Next" onclick={() => viewing++}><CaretRight size={22} /></button>{/if}
  </div>
{/if}

<style>
  .shell { min-height: 100dvh; }
  .top { display: flex; align-items: center; gap: 10px; padding: 16px var(--gutter); color: var(--text-2); font-weight: 600; font-size: 0.9rem; }
  .content { padding: 12px var(--gutter) 64px; max-width: 1680px; margin: 0 auto; }
  .content.narrow { max-width: 420px; padding-top: clamp(24px, 12vh, 120px); }
  .head { margin-bottom: 24px; }
  h1 { font-size: clamp(1.8rem, 3vw, 2.5rem); }
  .head p { color: var(--text-2); margin-top: 6px; }
  .description { white-space: pre-line; max-width: 70ch; }
  .skeleton.title { height: 52px; width: 300px; border-radius: 12px; margin-bottom: 24px; }
  .skeleton.grid { height: 60vh; border-radius: 12px; }
  .lock { display: grid; gap: 14px; justify-items: start; }
  .lock .glyph { display: grid; place-items: center; width: 56px; height: 56px; border-radius: 18px; background: var(--surface-2); color: var(--text-2); }
  .lock h1 { font-size: 1.6rem; }
  .lock p { color: var(--text-2); }
  .lock .field { width: 100%; }
  .error { color: var(--danger); }
  .grid { position: relative; }
  .tile { position: absolute; padding: 0; border: 0; overflow: hidden; border-radius: 2px; background: var(--surface-2); cursor: zoom-in; }
  .tile:disabled { cursor: default; }
  .tile canvas, .tile img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .tile img { transition: transform var(--t) var(--ease-out); }
  .tile:hover:not(:disabled) img { transform: scale(1.025); }
  .talk { max-width: 640px; margin-top: 48px; }
  .talk h2 { font-size: 1.1rem; font-weight: 650; margin-bottom: 18px; }
  .talk ol { display: grid; gap: 18px; }
  .talk li { display: flex; gap: 12px; align-items: flex-start; }
  .talk .avatar { width: 30px; height: 30px; font-size: 0.72rem; }
  .who { font-size: 0.84rem; }
  .who time { color: var(--text-3); font-size: 0.76rem; margin-left: 6px; }
  .body { white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.45; margin-top: 3px; }
  .about { position: relative; display: block; width: 48px; height: 48px; margin-top: 6px; border-radius: var(--r-xs); overflow: hidden; background: var(--surface-2); }
  .about canvas, .about img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .badge { position: absolute; top: 6px; right: 6px; display: grid; place-items: center; width: 22px; height: 22px; border-radius: 50%; background: rgb(0 0 0 / 0.45); color: #fff; }
  .viewer:focus { outline: none; }
  .viewer { position: fixed; inset: 0; z-index: 70; background: #000; animation: viewer-in 200ms var(--ease-out); }
  @keyframes viewer-in { from { opacity: 0; } }
  .bar { position: absolute; z-index: 2; inset: 0 0 auto 0; display: flex; align-items: center; padding: 10px 12px; background: linear-gradient(rgb(0 0 0 / 0.55), transparent); }
  .bar .spacer { flex: 1; }
  .bar .icon-btn { color: #fff; }
  .stage { position: absolute; inset: 0; }
  .stage canvas, .stage img, .stage video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  .stage video { z-index: 1; }
  .unplayable { position: absolute; inset: 0; margin: 0; display: flex; justify-content: center; }
  .unplayable figcaption { position: absolute; bottom: 12px; max-width: calc(100% - 24px); padding: 8px 12px; border-radius: var(--r); background: var(--bg); box-shadow: var(--shadow-2); color: var(--text); font-size: 0.875rem; text-align: center; }
  .preview { opacity: 0; transition: opacity 200ms var(--ease-out); }
  .preview.loaded { opacity: 1; }
  .nav { position: absolute; z-index: 2; top: 50%; translate: 0 -50%; width: 46px; height: 46px; background: rgb(0 0 0 / 0.35); color: #fff; }
  .prev { left: 12px; }
  .next { right: 12px; }
</style>
