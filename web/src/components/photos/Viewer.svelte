<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Archive from "phosphor-svelte/lib/Archive";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import ArrowLeft from "phosphor-svelte/lib/ArrowLeft";
  import CalendarDots from "phosphor-svelte/lib/CalendarDots";
  import Heart from "phosphor-svelte/lib/Heart";
  import PlusSquare from "phosphor-svelte/lib/PlusSquare";
  import Trash from "phosphor-svelte/lib/Trash";
  import CaretLeft from "phosphor-svelte/lib/CaretLeft";
  import ChatCircle from "phosphor-svelte/lib/ChatCircle";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import DotsThreeVertical from "phosphor-svelte/lib/DotsThreeVertical";
  import FileZip from "phosphor-svelte/lib/FileZip";
  import Globe from "phosphor-svelte/lib/Globe";
  import Info from "phosphor-svelte/lib/Info";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import LockSimpleOpen from "phosphor-svelte/lib/LockSimpleOpen";
  import PauseCircle from "phosphor-svelte/lib/PauseCircle";
  import PlayCircle from "phosphor-svelte/lib/PlayCircle";
  import SlidersHorizontal from "phosphor-svelte/lib/SlidersHorizontal";
  import { untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { PhotoAssetDetailStore, PhotoLibraryEventsStore, SetPhotoFidelityStore } from "$houdini";
  import { request } from "$lib/graphql.js";
  import { followSubscription } from "$lib/live.js";
  import { bytes } from "$lib/format.js";
  import { app } from "$lib/session.svelte.js";
  import { Thread } from "$lib/photos/social.svelte.js";
  import { thumbhash } from "$lib/photos/thumbhash.js";
  import { attachStream, startPhotoStream, stopPhotoStream } from "$lib/photos/stream.js";
  import { modal } from "$lib/modal.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import { downloadFile, downloadPhotos } from "./download.js";
  import Editor from "./editor/Editor.svelte";
  import PanoramaView from "./PanoramaView.svelte";
  import LikeButton from "./social/LikeButton.svelte";
  import PhotoThread from "./social/PhotoThread.svelte";

  /**
   * One photo or video at a time over everything: `assets` (the timeline's
   * loaded tiles, newest first) to step through, `id` the one shown.
   * `locked` is the Locked Folder's viewer; `onmove(id)` moves the one shown
   * into the Locked Folder, or out of it there. `element` is the viewer's
   * own, for a dialog to show over it. `actions(tile)` names what else can be
   * done to it ("favorite", "album", "edit", "archive", "trash", "restore"),
   * and `onaction(action, tile, detail)` does it. `social` (`{ albumId,
   * changed }`), when opened from an album, adds its likes and comments.
   * `onedited(asset)` hears of an edit saved or reverted here.
   */
  let { assets, id, onclose, onstep, locked = false, onmove = null, element = $bindable(null), actions = () => [], onaction = null, social = null, onedited = () => {} } = $props();

  let index = $derived(assets.findIndex((asset) => asset.workId === id));
  let tile = $derived(assets[index] ?? null);
  let detail = $state(null);
  let error = $state("");
  let showInfo = $state(false);
  let showComments = $state(false);
  let previewLoaded = $state(false);
  let zoom = $state({ scale: 1, x: 0, y: 0 });
  // A motion photo's clip plays while it's toggled on, or while the picture is held.
  let motionOn = $state(false);
  let holding = $state(false);
  let holdTimer = null;
  // The burst frame shown in place of the cover; null is the cover.
  let burstPick = $state(null);
  // The Top Shot frame (a `FRAME` file's id) shown in place of the photo; null is the photo.
  let framePick = $state(null);
  let editing = $state(false);
  let sphere = $state(true);

  $effect(() => {
    const current = id;
    detail = null;
    error = "";
    previewLoaded = false;
    zoom = { scale: 1, x: 0, y: 0 };
    motionOn = false;
    holding = false;
    burstPick = null;
    framePick = null;
    request(new PhotoAssetDetailStore(), { id: current }, { policy: "CacheOrNetwork" })
      .then((data) => {
        if (id !== current) return;
        if (data.photoAsset) detail = data.photoAsset;
        else error = "This photo isn’t here any more.";
      })
      .catch((cause) => { if (id === current) error = cause.message; });
  });

  // An album's likes and comments on the one shown, read again as the album's activity changes.
  let socialAlbum = $derived(social?.albumId ?? null);
  let thread = $derived(socialAlbum ? new Thread(socialAlbum, id) : null);
  $effect(() => {
    void social?.changed;
    const current = thread;
    if (current) untrack(() => current.load());
  });

  // The next one's preview, so stepping is instant.
  $effect(() => {
    const next = assets[index + 1] ?? assets[index - 1];
    if (!next) return;
    request(new PhotoAssetDetailStore(), { id: next.workId }, { policy: "CacheOrNetwork" })
      .then((data) => { if (data.photoAsset?.previewUrl) new Image().src = mediaUrl(data.photoAsset.previewUrl); })
      .catch(() => {});
  });

  // The timeline under it stays where it was.
  $effect(() => {
    document.documentElement.classList.add("photo-viewing");
    return () => document.documentElement.classList.remove("photo-viewing");
  });

  // Closing hands focus to the tile of the photo shown last, which may not be the one opened.
  let lastShown = untrack(() => id);
  $effect(() => { if (id) lastShown = id; });
  const tileShown = () => document.querySelector(`[data-photo="${CSS.escape(lastShown)}"]`);

  const step = (by) => { const next = assets[index + by]; if (next) onstep(next.workId); };
  let shown = $derived(detail ?? tile);
  let isVideo = $derived(shown?.media === "VIDEO");
  let raw = $derived(detail?.files?.find((file) => file.role === "RAW") ?? null);
  let frames = $derived(detail?.files?.filter((file) => file.role === "FRAME") ?? []);
  let burst = $derived(detail?.burstFrames?.length > 1 ? detail.burstFrames : []);
  let picked = $derived(burstPick ? burst.find((frame) => frame.workId === burstPick) ?? null : null);
  // Top Shot's other frames are files of the photo itself, not photos of their own.
  let topShot = $derived(!burst.length && !isVideo && frames.length ? frames.filter((file) => file.url) : []);
  let pickedFrame = $derived(framePick ? topShot.find((file) => file.id === framePick) ?? null : null);
  let playing = $derived(Boolean(detail?.motionUrl) && (motionOn || holding) && !picked && !pickedFrame);
  let panorama = $derived(Boolean(detail?.isPanorama && sphere && !isVideo));
  // Only its owner edits a photo, and not in the Locked Folder.
  let editable = $derived(Boolean(detail && !locked && detail.ownerId === app.viewer?.id && (isVideo || detail.originalPreviewUrl)));
  let trim = $derived(isVideo ? detail?.edit?.recipe?.trim ?? null : null);
  // A video plays through a session, as a title does: the file itself where
  // this browser decodes it, a stream transcoded live for it where it doesn't.
  let videoWork = $derived(isVideo && detail ? detail.workId : null);
  let stream = $state(null);
  let streamFailed = $state("");
  let player = $state(null);
  $effect(() => {
    const work = videoWork;
    stream = null;
    streamFailed = "";
    if (!work) return;
    let live = true;
    let opened = null;
    startPhotoStream(work)
      .then((started) => { if (live) stream = opened = started; else stopPhotoStream(started); })
      .catch((cause) => { if (live) streamFailed = unplayable(cause); });
    return () => { live = false; stopPhotoStream(opened); };
  });
  // From the kept span's start; `keepInTrim` holds it to its end.
  $effect(() => {
    if (!player || !stream) return;
    return attachStream(player, stream, (why) => (streamFailed = why), untrack(() => (trim ? trim.startMs / 1000 : 0)));
  });
  const unplayable = (cause) =>
    cause?.message?.includes("Locked Folder") ? "Unlock the Locked Folder to play this video." : "This video can't be played here. Download it to watch it.";
  function directFailed(event) {
    if (stream?.route === "DIRECT" && event.currentTarget.getAttribute("src")) streamFailed = "This browser can't play this video. Download it to watch it.";
  }
  // A motion photo's clip opens its session once the photo has been shown a
  // moment, so holding it plays at once even where it's transcoded.
  let motionWork = $derived(detail?.motionUrl ? detail.workId : null);
  let motionStream = $state(null);
  let motionVideo = $state(null);
  $effect(() => {
    const work = motionWork;
    motionStream = null;
    if (!work) return;
    let live = true;
    let opened = null;
    const soon = setTimeout(() => {
      startPhotoStream(work, { motion: true })
        .then((started) => { if (live) motionStream = opened = started; else stopPhotoStream(started); })
        .catch(() => {});
    }, 250);
    return () => { live = false; clearTimeout(soon); stopPhotoStream(opened); };
  });
  $effect(() => {
    if (!motionVideo || !motionStream) return;
    return attachStream(motionVideo, motionStream, () => (motionStream = null));
  });
  $effect(() => {
    const clip = motionVideo;
    if (!clip) return;
    if (playing) { clip.currentTime = 0; clip.play().catch(() => {}); }
    else clip.pause();
  });
  function keepInTrim(event) {
    if (!trim) return;
    const player = event.currentTarget;
    if (player.currentTime < trim.startMs / 1000 - 0.1) player.currentTime = trim.startMs / 1000;
    if (trim.endMs != null && player.currentTime >= trim.endMs / 1000) {
      player.pause();
      player.currentTime = trim.startMs / 1000;
    }
  }
  // Full size where the browser reads the file itself; a sphere needs every pixel it has.
  const sphereSource = (asset) =>
    asset.edit?.editedUrl ?? (asset.originalUrl && /\.(jpe?g|png|webp|avif)$/i.test(asset.fileName ?? "") ? asset.originalUrl : asset.previewUrl);

  // What "download" saves: the original while it's kept, else the copy kept in its place.
  // A phone's bar keeps to one row: what's used less is in More there.
  const phone = new MediaQuery("max-width: 759px");

  let kept = $derived.by(() => {
    if (!detail) return null;
    if (detail.originalUrl) return { url: detail.originalUrl, name: detail.fileName || "photo", label: "Download original" };
    const copy = detail.files?.find((file) => file.role === "PRIMARY" && file.origin === "OPTIMIZED");
    if (!copy?.url) return null;
    const extension = copy.mime.split("/")[1]?.replace("jpeg", "jpg") ?? "bin";
    return { url: copy.url, name: `${stem(detail.fileName)}.${extension}`, label: "Download kept copy" };
  });
  const stem = (name) => (name || "photo").replace(/\.[^.]+$/, "");
  /** Save one of its files, after asking what to leave out of it. */
  const save = (url, name) => attempt(() => downloadFile(url, name, { others: detail?.ownerId !== app.viewer?.id }));

  // Wait for background still-image edit rendering over the live subscription,
  // falling back to polling only while the WebSocket is unavailable.
  let pendingEditWorkId = $derived(detail?.edit?.state === "PENDING" ? id : null);
  function refreshPendingEdit(current) {
    request(new PhotoAssetDetailStore(), { id: current }, { policy: "NetworkOnly" })
      .then((data) => {
        if (id !== current || !data.photoAsset) return;
        detail = data.photoAsset;
        if (data.photoAsset.edit?.state !== "PENDING") onedited(data.photoAsset);
      })
      .catch(() => {});
  }
  $effect(() => {
    const current = pendingEditWorkId;
    if (!current) return;
    const events = new PhotoLibraryEventsStore();
    return followSubscription(
      events,
      (data) => {
        const ev = data?.photoLibraryEvents;
        if (ev?.workId === current && ev.kind === "EDIT_SETTLED") refreshPendingEdit(current);
      },
      () => refreshPendingEdit(current),
      900,
    );
  });
  function edited(next) {
    detail = { ...detail, ...next };
    onedited(next);
  }

  // Why the storage saver kept a photo's original instead of a copy.
  const KEPT = {
    RAW: "it’s a RAW file",
    SAME_FORMAT: "already the copies’ format and size",
    COMPACT: "already compact",
    SMALL_SAVING: "a copy saved too little",
    TRANSPARENT: "it has transparency",
    TOO_LARGE: "too large to copy",
    ANIMATED: "it’s an animation",
    PARTS_UNREAD: "some of it couldn’t be read",
  };

  async function keep(fidelity) {
    const result = await attempt(
      () => new SetPhotoFidelityStore().mutate({ workIds: [id], fidelity }),
      fidelity === "ORIGINAL" ? "The original will be kept" : "Kept with the storage saver",
    );
    const changed = result?.data?.setPhotoFidelity?.[0];
    if (changed && detail?.workId === changed.workId) detail = { ...detail, ...changed };
  }
  // The picture fits the stage whole, its shape kept.
  let stageWidth = $state(0);
  let stageHeight = $state(0);
  let fit = $derived.by(() => {
    const aspect = shown?.aspectRatio || 1.5;
    const width = Math.min(stageWidth, stageHeight * aspect);
    return { width: Math.round(width), height: Math.round(width / aspect) };
  });

  function keydown(event) {
    if (editing || event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.target instanceof Element && event.target.closest("input, textarea, [contenteditable]")) return;
    if (event.key === "Escape") { if (zoom.scale > 1) zoom = { scale: 1, x: 0, y: 0 }; else onclose(); }
    else if (event.key === "ArrowRight") step(1);
    else if (event.key === "ArrowLeft") step(-1);
    else if (event.key === "i") { showInfo = !showInfo; showComments = false; }
    else if (event.key === "m" && detail?.motionUrl) motionOn = !motionOn;
    else if (event.key === "e" && editable) editing = true;
    else return;
    event.preventDefault();
  }

  // Double-click zooms in on where it was clicked; dragging pans while zoomed; a swipe steps.
  let stage = $state();
  let drag = null;
  function toggleZoom(event) {
    if (isVideo || panorama) return;
    if (zoom.scale > 1) { zoom = { scale: 1, x: 0, y: 0 }; return; }
    const rect = stage.getBoundingClientRect();
    const scale = 2.5;
    zoom = { scale, x: (rect.width / 2 - (event.clientX - rect.left)) * (scale - 1), y: (rect.height / 2 - (event.clientY - rect.top)) * (scale - 1) };
  }
  function release() {
    clearTimeout(holdTimer);
    holding = false;
  }
  function pointerdown(event) {
    if (isVideo || panorama || event.button !== 0) return;
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY, start: { ...zoom }, moved: false };
    // Holding a motion photo still plays its clip, as on a phone.
    if (detail?.motionUrl && zoom.scale === 1) holdTimer = setTimeout(() => (holding = true), 280);
  }
  function pointermove(event) {
    if (!drag || drag.id !== event.pointerId) return;
    const dx = event.clientX - drag.x, dy = event.clientY - drag.y;
    if (Math.abs(dx) + Math.abs(dy) > 6) { drag.moved = true; clearTimeout(holdTimer); }
    if (zoom.scale > 1) zoom = { ...zoom, x: drag.start.x + dx, y: drag.start.y + dy };
  }
  function pointerup(event) {
    release();
    if (!drag || drag.id !== event.pointerId) return;
    const dx = event.clientX - drag.x, dy = event.clientY - drag.y;
    if (zoom.scale === 1 && drag.moved && Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy) * 1.5) step(dx < 0 ? 1 : -1);
    drag = null;
  }

  const fullDate = (value, offsetMinutes) => {
    const date = new Date(value);
    // Shown in the zone it was taken in, when the camera said.
    if (offsetMinutes == null) return date.toLocaleString(undefined, { dateStyle: "full", timeStyle: "short" });
    const local = new Date(date.getTime() + offsetMinutes * 60_000);
    const sign = offsetMinutes < 0 ? "−" : "+";
    const abs = Math.abs(offsetMinutes);
    const zone = `UTC${sign}${Math.floor(abs / 60)}${abs % 60 ? `:${String(abs % 60).padStart(2, "0")}` : ""}`;
    return `${local.toLocaleString(undefined, { dateStyle: "full", timeStyle: "short", timeZone: "UTC" })} · ${zone}`;
  };
  const megapixels = (w, h) => (w && h ? `${((w * h) / 1e6).toFixed(1)} MP · ${w} × ${h}` : null);
  const coordinates = (location) => `${location.latitude.toFixed(5)}, ${location.longitude.toFixed(5)}`;
  // "Kyoto, Japan" rather than "Kyoto, Kyoto, Japan": a city named for its region says it once.
  const placeName = (place) => [place.name, place.region, place.country].filter((part, i, all) => part && part !== all[i - 1]).join(", ");
</script>

<svelte:window onkeydown={keydown} />

<div class="viewer" role="dialog" aria-modal="true" aria-label="Photo viewer" bind:this={element} use:modal={{ returnTo: tileShown }}>
  <div class="bar">
    <button class="icon-btn" type="button" aria-label="Back" onclick={onclose}><ArrowLeft /></button>
    <span class="spacer"></span>
    {#if raw}<Chip label="RAW" shape="square" look="outline" title="Shot with a RAW file beside it" />{/if}
    {#if detail?.isPanorama && !isVideo}
      <button class="icon-btn" type="button" aria-label={sphere ? "Show it flat" : "Look around in 360°"} title={sphere ? "Show it flat" : "Look around in 360°"} aria-pressed={sphere} class:on={sphere} onclick={() => (sphere = !sphere)}><Globe /></button>
    {/if}
    {#if editable}
      <button class="icon-btn" type="button" aria-label={isVideo ? "Trim" : "Edit"} title={isVideo ? "Trim" : "Edit"} onclick={() => (editing = true)}><SlidersHorizontal /></button>
    {/if}
    {#if detail?.motionUrl}
      <button class="icon-btn" type="button" aria-label={motionOn ? "Stop the motion" : "Play the motion"} aria-pressed={motionOn} class:on={motionOn} onclick={() => (motionOn = !motionOn)}>
        {#if motionOn}<PauseCircle />{:else}<PlayCircle />{/if}
      </button>
    {/if}
    {#if tile}
      {@const can = actions(tile)}
      {#if thread}
        <LikeButton {thread} />
        <button class="icon-btn comments" type="button" aria-label="Comments" title="Comments" aria-pressed={showComments} class:on={showComments} onclick={() => { showComments = !showComments; showInfo = false; }}>
          <ChatCircle />{#if thread.comments?.length}<span class="tally">{thread.comments.length}</span>{/if}
        </button>
      {/if}
      {#if can.includes("favorite") && !thread}<button class="icon-btn" type="button" aria-label={tile.favorite ? "Unfavorite" : "Favorite"} aria-pressed={tile.favorite} class:fav={tile.favorite} onclick={() => onaction?.("favorite", tile, detail)}><Heart weight={tile.favorite ? "fill" : "regular"} /></button>{/if}
      {#if !phone.current}
        {#if can.includes("album")}<button class="icon-btn" type="button" aria-label="Add to album" title="Add to album" onclick={() => onaction?.("album", tile, detail)}><PlusSquare /></button>{/if}
        {#if can.includes("edit")}<button class="icon-btn" type="button" aria-label="Edit date and place" title="Edit date and place" onclick={() => onaction?.("edit", tile, detail)}><CalendarDots /></button>{/if}
        {#if can.includes("archive")}<button class="icon-btn" type="button" aria-label={tile.archived ? "Unarchive" : "Archive"} title={tile.archived ? "Unarchive" : "Archive"} onclick={() => onaction?.("archive", tile, detail)}><Archive /></button>{/if}
      {/if}
      {#if can.includes("restore")}<button class="icon-btn" type="button" aria-label="Restore" title="Restore" onclick={() => onaction?.("restore", tile, detail)}><ArrowCounterClockwise /></button>{/if}
      {#if can.includes("trash")}<button class="icon-btn" type="button" aria-label="Move to trash" title="Move to trash" onclick={() => onaction?.("trash", tile, detail)}><Trash /></button>{/if}
    {/if}
    {#if phone.current}
      <!-- Downloads are in More. -->
    {:else if detail?.edit?.editedUrl || detail?.edit?.trimmedUrl}
      <Menu width={240} portal={element ?? undefined}>
        {#snippet trigger(props)}<button {...props} class="icon-btn" type="button" aria-label="Download"><DownloadSimple /></button>{/snippet}
        {#if detail.edit.editedUrl}
          <MenuItem icon={DownloadSimple} onSelect={() => save(detail.edit.editedUrl, `${stem(detail.fileName)}-edited.jpg`)}>Download edited</MenuItem>
        {/if}
        {#if detail.edit.trimmedUrl}
          <MenuItem icon={DownloadSimple} onSelect={() => save(detail.edit.trimmedUrl, `${stem(detail.fileName)}-trimmed.mp4`)}>Download trimmed</MenuItem>
        {/if}
        {#if kept}<MenuItem icon={DownloadSimple} onSelect={() => save(kept.url, kept.name)}>{kept.label}</MenuItem>{/if}
      </Menu>
    {:else if kept}
      <button class="icon-btn" type="button" aria-label={kept.label} title={kept.label} onclick={() => save(kept.url, kept.name)}><DownloadSimple /></button>
    {/if}
    <button class="icon-btn" type="button" aria-label="Details" aria-pressed={showInfo} class:on={showInfo} onclick={() => { showInfo = !showInfo; showComments = false; }}><Info /></button>
    <Menu width={250} portal={element ?? undefined}>
      {#snippet trigger(props)}<button {...props} class="icon-btn" type="button" aria-label="More"><DotsThreeVertical /></button>{/snippet}
      {#if thread && tile && actions(tile).includes("favorite")}
        <MenuItem icon={Heart} onSelect={() => onaction?.("favorite", tile, detail)}>{tile.favorite ? "Remove from favorites" : "Add to favorites"}</MenuItem>
      {/if}
      {#if phone.current && tile}
        {@const can = actions(tile)}
        {#if can.includes("album")}<MenuItem icon={PlusSquare} onSelect={() => onaction?.("album", tile, detail)}>Add to album</MenuItem>{/if}
        {#if can.includes("edit")}<MenuItem icon={CalendarDots} onSelect={() => onaction?.("edit", tile, detail)}>Edit date and place</MenuItem>{/if}
        {#if can.includes("archive")}<MenuItem icon={Archive} onSelect={() => onaction?.("archive", tile, detail)}>{tile.archived ? "Unarchive" : "Archive"}</MenuItem>{/if}
      {/if}
      {#if phone.current}
        {#if detail?.edit?.editedUrl}<MenuItem icon={DownloadSimple} onSelect={() => save(detail.edit.editedUrl, `${stem(detail.fileName)}-edited.jpg`)}>Download edited</MenuItem>{/if}
        {#if detail?.edit?.trimmedUrl}<MenuItem icon={DownloadSimple} onSelect={() => save(detail.edit.trimmedUrl, `${stem(detail.fileName)}-trimmed.mp4`)}>Download trimmed</MenuItem>{/if}
        {#if kept}<MenuItem icon={DownloadSimple} onSelect={() => save(kept.url, kept.name)}>{kept.label}</MenuItem>{/if}
      {/if}
      {#if pickedFrame}
        <MenuItem icon={DownloadSimple} onSelect={() => save(pickedFrame.url, `${stem(detail.fileName)}-frame-${topShot.indexOf(pickedFrame) + 1}.jpg`)}>Download this frame</MenuItem>
      {/if}
      <MenuItem icon={FileZip} onSelect={() => attempt(() => downloadPhotos({ workIds: [id] }, { others: detail?.ownerId !== app.viewer?.id }))}>Download as zip</MenuItem>
      {#if onmove}
        <MenuItem icon={locked ? LockSimpleOpen : LockSimple} onSelect={() => onmove(id)}>{locked ? "Move out of Locked Folder" : "Move to Locked Folder"}</MenuItem>
      {/if}
    </Menu>
  </div>

  <div class="layout" class:info={showInfo || (showComments && thread)}>
    <div class="stage" bind:this={stage} bind:clientWidth={stageWidth} bind:clientHeight={stageHeight} role="presentation" ondblclick={toggleZoom} onpointerdown={pointerdown} onpointermove={pointermove} onpointerup={pointerup} onpointercancel={() => { drag = null; release(); }} oncontextmenu={(event) => { if (detail?.motionUrl) event.preventDefault(); }}>
      {#if error}
        <p class="error" role="alert">{error}</p>
      {:else if shown}
        {#if isVideo && detail}
          {#if streamFailed}
            <figure class="unplayable">
              {#if detail.posterUrl ?? shown.thumbUrl}<img src={mediaUrl(detail.posterUrl ?? shown.thumbUrl)} alt="" draggable="false" />{/if}
              <figcaption>{streamFailed}</figcaption>
            </figure>
          {:else}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video bind:this={player} poster={detail.posterUrl ?? shown.thumbUrl ? mediaUrl(detail.posterUrl ?? shown.thumbUrl) : undefined} controls autoplay playsinline ontimeupdate={keepInTrim} onplay={keepInTrim} onerror={directFailed}></video>
          {/if}
        {:else if panorama}
          <PanoramaView src={mediaUrl(sphereSource(detail))} label={detail.fileName || "Panorama"} />
        {:else}
          <div class="frame" style:width="{fit.width}px" style:height="{fit.height}px" style:transform="translate({zoom.x}px, {zoom.y}px) scale({zoom.scale})" class:zoomed={zoom.scale > 1}>
            {#if shown.thumbhash}<canvas use:thumbhash={shown.thumbhash} aria-hidden="true"></canvas>{/if}
            {#if shown.thumbUrl}<img src={mediaUrl(shown.thumbUrl)} alt="" draggable="false" />{/if}
            {#if detail?.isAnimated && !detail.edit && detail.originalUrl}
              <!-- Animations play from their original; a preview is one still frame. -->
              <img src={mediaUrl(detail.originalUrl)} alt="" draggable="false" class="preview" class:loaded={previewLoaded} onload={() => (previewLoaded = true)} />
            {:else if detail?.previewUrl}<img src={mediaUrl(detail.previewUrl)} alt="" draggable="false" class="preview" class:loaded={previewLoaded} onload={() => (previewLoaded = true)} />{/if}
            {#if picked}
              {#if picked.thumbhash}<canvas use:thumbhash={picked.thumbhash} aria-hidden="true"></canvas>{/if}
              {#if picked.previewUrl}<img src={mediaUrl(picked.previewUrl)} alt="" draggable="false" />{/if}
            {:else if pickedFrame}
              <img class="other-frame" src={mediaUrl(pickedFrame.url)} alt="" draggable="false" />
            {/if}
            {#if motionStream}
              <!-- svelte-ignore a11y_media_has_caption -->
              <video class="motion" class:shown={playing} bind:this={motionVideo} autoplay={playing} muted playsinline preload="auto" loop={motionOn} onended={() => (holding = false)}></video>
            {/if}
          </div>
        {/if}
      {/if}
      {#if index > 0}<button class="nav prev icon-btn" type="button" aria-label="Newer" onclick={() => step(-1)}><CaretLeft size={22} /></button>{/if}
      {#if index >= 0 && index < assets.length - 1}<button class="nav next icon-btn" type="button" aria-label="Older" onclick={() => step(1)}><CaretRight size={22} /></button>{/if}
      {#if burst.length}
        <div class="burst" role="group" aria-label="Burst, {burst.length} frames">
          {#each burst as frame, i (frame.workId)}
            <button type="button" class:current={(burstPick ?? detail.workId) === frame.workId} aria-label="Frame {i + 1} of {burst.length}" aria-pressed={(burstPick ?? detail.workId) === frame.workId} onclick={() => (burstPick = i === 0 ? null : frame.workId)}>
              {#if frame.thumbhash}<canvas use:thumbhash={frame.thumbhash} aria-hidden="true"></canvas>{/if}
              {#if frame.thumbUrl}<img src={mediaUrl(frame.thumbUrl)} alt="" draggable="false" />{/if}
            </button>
          {/each}
        </div>
      {:else if topShot.length}
        <div class="burst" role="group" aria-label="Top Shot, {topShot.length + 1} frames">
          <button type="button" class:current={!framePick} aria-label="The photo" aria-pressed={!framePick} onclick={() => (framePick = null)}>
            {#if shown.thumbhash}<canvas use:thumbhash={shown.thumbhash} aria-hidden="true"></canvas>{/if}
            {#if shown.thumbUrl}<img src={mediaUrl(shown.thumbUrl)} alt="" draggable="false" />{/if}
          </button>
          {#each topShot as file, i (file.id)}
            <button type="button" class:current={framePick === file.id} aria-label="Other frame {i + 1} of {topShot.length}" aria-pressed={framePick === file.id} onclick={() => (framePick = file.id)}>
              <img src={mediaUrl(file.url)} alt="" draggable="false" loading="lazy" decoding="async" />
            </button>
          {/each}
        </div>
      {/if}
    </div>

    {#if showComments && thread}
      <PhotoThread {thread} />
    {:else if showInfo}
      <aside class="details" aria-label="Details">
        {#if detail}
          <dl>
            {#if detail.owner && detail.ownerId !== app.viewer?.id}<div><dt>Shared by</dt><dd>{detail.owner.name}</dd></div>{/if}
            {#if detail.fileName}<div><dt>File</dt><dd class="name">{detail.fileName}</dd></div>{/if}
            <div><dt>Taken</dt><dd>{fullDate(detail.takenAt, detail.takenOffsetMinutes)}</dd></div>
            {#if detail.cameraMake || detail.cameraModel}<div><dt>Camera</dt><dd>{[detail.cameraMake, detail.cameraModel].filter(Boolean).join(" ")}</dd></div>{/if}
            {#if detail.lens}<div><dt>Lens</dt><dd>{detail.lens}</dd></div>{/if}
            {#if megapixels(detail.width, detail.height)}<div><dt>Size</dt><dd>{megapixels(detail.width, detail.height)}</dd></div>{/if}
            {#if detail.location}<div><dt>Location</dt><dd>{#if detail.place}<span class="place">{placeName(detail.place)}</span>{/if}<span class="mono" class:coords={detail.place}>{coordinates(detail.location)}{#if detail.location.altitude != null} · {Math.round(detail.location.altitude)} m{/if}</span></dd></div>{/if}
            {#if detail.hasMotion || detail.hasGainMap || detail.isPanorama || detail.isAnimated || burst.length}
              <div><dt>Kind</dt><dd>{[detail.hasMotion && "Motion photo", burst.length && `Burst of ${burst.length}`, detail.hasGainMap && "HDR", detail.isPanorama && "Panorama", detail.isAnimated && "Animation"].filter(Boolean).join(" · ")}</dd></div>
            {/if}
            {#if detail.edit}
              <div><dt>Edited</dt><dd>{new Date(detail.edit.savedAt).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}{#if detail.edit.state === "PENDING"} · saving…{:else if detail.edit.state === "FAILED"} · couldn’t be made{/if}</dd></div>
            {/if}
            {#if raw}<div><dt>RAW</dt><dd>Always kept as original · <button class="link" type="button" onclick={() => save(raw.url, "")}>{bytes(raw.sizeBytes)} · download</button></dd></div>{/if}
            {#if frames.length}<div><dt>Frames</dt><dd>{frames.length} more {frames.length === 1 ? "shot" : "shots"} of the moment</dd></div>{/if}
            <div>
              <dt>Kept as</dt>
              <dd>
                {#if detail.fidelity === "ORIGINAL"}Original{:else if detail.keptOriginal && detail.hasOriginal}Storage saver · original kept: {KEPT[detail.keptOriginal] ?? "no copy"}{:else if detail.hasOriginal}Storage saver · original until {detail.originalDiscardAt ? new Date(detail.originalDiscardAt).toLocaleDateString(undefined, { dateStyle: "medium" }) : "it’s optimized"}{:else}Storage saver{/if}
              </dd>
              {#if detail.ownerId !== app.viewer?.id}
                <!-- How it's kept is its owner's to change. -->
              {:else if detail.fidelity === "OPTIMIZED" && detail.hasOriginal && !detail.keptOriginal}
                <button class="btn ghost sm keep" type="button" onclick={() => keep("ORIGINAL")}>Keep the original</button>
              {:else if detail.fidelityOverride === "ORIGINAL"}
                <button class="btn ghost sm keep" type="button" onclick={() => keep(null)}>Follow the library’s setting</button>
              {/if}
            </div>
          </dl>
        {:else}
          <div class="stack" aria-busy="true">{#each Array(4) as _}<div class="skeleton line"></div>{/each}</div>
        {/if}
      </aside>
    {/if}
  </div>
</div>

{#if editing && detail}
  <Editor asset={detail} onclose={() => (editing = false)} onsaved={edited} />
{/if}

<style>
  :global(html.photo-viewing) { overflow: hidden; }
  .viewer { position: fixed; inset: 0; z-index: 70; display: grid; grid-template-rows: auto 1fr; background: #000; color: var(--text); animation: viewer-in 220ms var(--ease-out); }
  @keyframes viewer-in { from { opacity: 0; } }
  .bar { position: absolute; z-index: 2; inset: 0 0 auto 0; display: flex; align-items: center; gap: 6px; padding: 10px 12px; background: linear-gradient(rgb(0 0 0 / 0.55), transparent); }
  .bar .spacer { flex: 1; }
  .bar .icon-btn { color: #fff; }
  .bar .icon-btn.on { background: var(--surface-3); }
  .bar .icon-btn.fav { color: var(--danger); }
  .bar .comments { flex: none; display: inline-flex; align-items: center; width: auto; min-width: 40px; padding: 0 10px; gap: 6px; border-radius: 999px; }
  .bar .tally { font-size: 0.88rem; font-weight: 600; font-variant-numeric: tabular-nums; }
  .bar :global(.like) { color: #fff; }
  .bar :global(.like.on) { color: var(--danger); }
  .layout { grid-row: 1 / -1; display: grid; grid-template-columns: 1fr; min-height: 0; }
  .layout.info { grid-template-columns: 1fr 340px; }
  .stage { position: relative; display: grid; place-items: center; min-width: 0; min-height: 0; overflow: hidden; touch-action: none; user-select: none; }
  .frame { position: relative; transition: transform 260ms var(--ease-out); cursor: zoom-in; }
  .frame.zoomed { cursor: grab; transition: none; }
  .frame canvas, .frame img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  .preview { opacity: 0; transition: opacity 200ms var(--ease-out); }
  .preview.loaded { opacity: 1; }
  /* The stage's grid row has no height of its own, so a tall video fills it rather than sizing it. */
  .stage > video { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  .unplayable { position: absolute; inset: 0; margin: 0; display: flex; justify-content: center; }
  .unplayable img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; }
  .unplayable figcaption { position: absolute; bottom: 12px; max-width: calc(100% - 24px); padding: 8px 12px; border-radius: var(--r); background: var(--bg); box-shadow: var(--shadow-2); color: var(--text); font-size: 0.875rem; text-align: center; }
  .frame video.motion { position: absolute; inset: 0; width: 100%; height: 100%; max-width: none; max-height: none; object-fit: contain; opacity: 0; transition: opacity 160ms var(--ease-out); }
  .frame video.motion.shown { opacity: 1; }
  @keyframes motion-in { from { opacity: 0; } }
  .burst { position: absolute; bottom: 14px; left: 50%; translate: -50% 0; display: flex; gap: 6px; max-width: calc(100% - 24px); padding: 6px; overflow-x: auto; border-radius: 12px; background: rgb(0 0 0 / 0.45); backdrop-filter: blur(10px); }
  .burst button { position: relative; flex: none; width: 52px; height: 52px; padding: 0; border: 2px solid transparent; border-radius: 8px; overflow: hidden; background: var(--surface-2); cursor: pointer; transition: transform var(--t) var(--ease-out), border-color var(--t); }
  .burst button:hover { transform: translateY(-2px); }
  .burst button:active { transform: scale(0.96); }
  .burst button.current { border-color: var(--accent); }
  .burst canvas, .burst img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
  .frame img.other-frame { background: #000; animation: motion-in 160ms var(--ease-out); }
  .keep { margin-top: 8px; }
  .nav { position: absolute; top: 50%; translate: 0 -50%; width: 46px; height: 46px; background: rgb(0 0 0 / 0.35); color: #fff; opacity: 0; transition: opacity var(--t); }
  .stage:hover .nav, .nav:focus-visible { opacity: 1; }
  .viewer:focus { outline: none; }
  .prev { left: 12px; }
  .next { right: 12px; }
  .error { color: var(--text-2); }
  .details { padding: 64px 22px 22px; background: var(--bg-raised); border-left: 1px solid var(--line); overflow-y: auto; }
  dl { display: grid; gap: 18px; }
  dt { font-size: 0.72rem; font-weight: 600; letter-spacing: 0.14em; text-transform: uppercase; color: var(--text-3); margin-bottom: 4px; }
  dd { margin: 0; font-size: 0.92rem; color: var(--text); }
  .mono { font-variant-numeric: tabular-nums; }
  .place { display: block; }
  .coords { display: block; margin-top: 2px; font-size: 0.8rem; color: var(--text-3); }
  .name { overflow-wrap: anywhere; }
  .link { padding: 0; border: 0; background: none; font: inherit; color: inherit; cursor: pointer; }
  .link:hover { color: var(--accent); }
  .skeleton.line { height: 38px; border-radius: 8px; }
  @media (hover: none) { .nav { opacity: 0.8; } }
  @media (max-width: 759px) {
    .layout.info { grid-template-columns: 1fr; grid-template-rows: 1fr auto; }
    .details { max-height: 45vh; border-left: 0; border-top: 1px solid var(--line); padding-top: 18px; }
  }
</style>
