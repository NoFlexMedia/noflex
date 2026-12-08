<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  import Book from "phosphor-svelte/lib/Book";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import ImageIcon from "phosphor-svelte/lib/ImageIcon";
  import MusicNotes from "phosphor-svelte/lib/MusicNotes";
  import Tag from "phosphor-svelte/lib/Tag";
  import Television from "phosphor-svelte/lib/Television";
  import Chip from "$components/ui/Chip.svelte";

  const KIND_ICON = { MOVIE: FilmStrip, SERIES: Television, SEASON: Television, EPISODE: Television, ALBUM: MusicNotes, TRACK: MusicNotes, ARTIST: MusicNotes, AUDIO_BOOK: BookOpen, BOOK: Book, PHOTO: ImageIcon };

  function hue(text = "") {
    let hash = 0;
    for (let index = 0; index < text.length; index++) hash = (hash * 31 + text.charCodeAt(index)) | 0;
    return Math.abs(hash) % 360;
  }
</script>

<script>
  import { pickImage, sized, srcset } from "$lib/images.js";
  import { INDEXING_LABEL, watchIndexing } from "$lib/indexing.svelte.js";

  /**
   * `width` is the rendered CSS width, used to pick srcset candidates. `children`
   * replaces the placeholder drawn until the art loads and when there is none.
   */
  /**
   * `contain` shows the whole image over a blurred fill of itself rather than
   * cropping it to the box, for an audiobook's square cover in a poster's place.
   */
  let { work, kind = "poster", width = 220, eager = false, rounded = true, fallback = null, children = null, contain = false } = $props();
  let Glyph = $derived(KIND_ICON[work?.kind] ?? FilmStrip);

  // A headshot is asked for whole (no ratio), and cropped here on the face: providers' portraits
  // come at whatever shape they are, and a server that ignores the box sends them so anyway.
  const RATIO = { poster: 1.5, backdrop: 0.5625, thumb: 0.5625, logo: undefined, photo: undefined };
  // `fallback` lends its art (e.g. a show's) to children that have none.
  let url = $derived(pickImage(work?.images, kind) ?? pickImage(fallback?.images, kind === "thumb" ? "backdrop" : kind));
  let ratio = $derived(RATIO[kind]);
  let src = $derived(url ? sized(url, width, ratio && !contain ? width * ratio : undefined) : null);
  // Kept by the src they're about, so a new image starts over without an effect to reset them.
  let loadedSrc = $state(null);
  let failedSrc = $state(null);
  let cachedSrc = $state(null);
  let loaded = $derived(!!src && loadedSrc === src);
  let failed = $derived(!!src && failedSrc === src);
  let h = $derived(hue(work?.title));

  /**
   * An image the browser already holds (a page rebuilt on Back) paints at once:
   * resolving in again would land a poster morph on a blank placeholder.
   */
  function cached(img) {
    if (img.complete && img.naturalWidth) loadedSrc = cachedSrc = img.getAttribute("src");
  }
  // Backdrops and logos sit behind or beside a poster that already says so. A linked
  // server's title can't be followed from here, so it just shows what it has.
  let indexing = $derived((kind === "poster" || kind === "thumb") && !work?.server ? work?.indexing : null);
  let workId = $derived(work?.id);
  $effect(() => { if (indexing && workId) return watchIndexing(workId); });
</script>

<div class="art {kind}" class:rounded class:loaded class:contain class:cached={loaded && cachedSrc === src} style:--h={h}>
  {#if url && !failed && contain}<img class="fill" {src} alt="" aria-hidden="true" loading={eager ? "eager" : "lazy"} decoding="async" />{/if}
  {#if url && !failed}
    <img
      {src}
      srcset={contain ? undefined : srcset(url, width, ratio)}
      sizes="{width}px"
      alt=""
      loading={eager ? "eager" : "lazy"}
      fetchpriority={eager ? "high" : "auto"}
      decoding="async"
      onload={(event) => (loadedSrc = event.currentTarget.getAttribute("src"))}
      onerror={(event) => (failedSrc = event.currentTarget.getAttribute("src"))}
      {@attach cached}
    />
  {/if}
  {#if !url || failed || !loaded}
    <div class="fallback" class:pending={url && !failed} class:custom={children} aria-hidden="true">
      {#if children}
        {@render children()}
      {:else if kind !== "logo" && !indexing}
        <Glyph size={kind === "poster" ? 22 : 28} weight="light" />
        {#if kind === "poster" && work?.title}<span>{work.title}</span>{/if}
      {/if}
    </div>
  {/if}
  {#if indexing && url && !failed}
    <span class="indexing-on-art"><Chip label={INDEXING_LABEL[indexing]} icon={Tag} tone="progress" solid role="status" /></span>
  {:else if indexing}
    <div class="indexing" role="status">
      <span class="tag"><Tag size={24} weight="duotone" /></span>
      <span class="stage">{INDEXING_LABEL[indexing]}</span>
    </div>
  {/if}
</div>

<style>
  .art { position: relative; overflow: hidden; background: hsl(var(--h) 22% 12%); isolation: isolate; }
  .art.rounded { border-radius: var(--r); }
  .art.poster { aspect-ratio: 2 / 3; }
  .art.backdrop, .art.thumb { aspect-ratio: 16 / 9; }
  .art.photo { aspect-ratio: 1; }
  .art.logo { background: none; }
  .art { container-type: inline-size; }
  .indexing { position: absolute; inset: 0; z-index: 1; display: grid; place-content: center; justify-items: center; gap: 10px; padding: 8px; overflow: hidden; color: hsl(var(--h) 40% 88%); font-size: 0.78rem; font-weight: 600; text-align: center; animation: index-in 320ms var(--ease-out); }
  .indexing::before { content: ""; position: absolute; inset: 0; background: linear-gradient(105deg, transparent 30%, rgb(255 255 255 / 0.09) 50%, transparent 70%); transform: translateX(-100%); animation: index-sheen 2600ms ease-in-out infinite; }
  .tag { position: relative; display: grid; place-items: center; width: 52px; height: 52px; border-radius: 50%; background: rgb(255 255 255 / 0.09); }
  .tag::after { content: ""; position: absolute; inset: 0; border-radius: inherit; border: 1.5px solid currentColor; animation: index-ring 2000ms var(--ease-out) infinite; }
  .indexing-on-art { position: absolute; z-index: 1; top: 8px; left: 8px; right: 8px; display: flex; animation: index-in 320ms var(--ease-out); }
  /* A wide card's title sits along its bottom. */
  .thumb .indexing { place-content: start; grid-auto-flow: column; align-items: center; justify-items: start; padding: 14px; }
  @container (max-width: 120px) { .stage { display: none; } }
  @keyframes index-in { from { opacity: 0; } }
  @keyframes index-sheen { to { transform: translateX(100%); } }
  @keyframes index-ring { from { transform: scale(1); opacity: 0.55; } to { transform: scale(1.55); opacity: 0; } }
  img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; opacity: 0; transform: scale(1.04); filter: blur(10px); transition: opacity 520ms var(--ease-out), transform 900ms var(--ease-out), filter 520ms var(--ease-out); }
  .logo img { object-fit: contain; object-position: left bottom; }
  .contain img { object-fit: contain; }
  .contain img.fill { object-fit: cover; transform: scale(1.3); filter: blur(18px) brightness(0.55) saturate(1.2); }
  .contain.loaded img.fill { transform: scale(1.3); filter: blur(18px) brightness(0.55) saturate(1.2); }
  /* A portrait fills its square, cut a quarter of the way down: where a headshot's face is. */
  .photo img { object-position: 50% 25%; }
  .loaded img { opacity: 1; transform: none; filter: none; }
  .cached img { transition: none; }
  .fallback {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    gap: 10px;
    padding: 14%;
    color: hsl(var(--h) 40% 78% / 0.7);
    background:
      radial-gradient(120% 80% at 0% 0%, hsl(var(--h) 50% 30% / 0.9), transparent 60%),
      radial-gradient(90% 70% at 100% 100%, hsl(calc(var(--h) + 40) 45% 22% / 0.9), transparent 70%),
      hsl(var(--h) 25% 10%);
    transition: opacity 400ms var(--ease-out);
  }
  .fallback.pending { opacity: 0.6; }
  .fallback.custom { display: block; padding: 0; background: none; }
  .fallback span { font-weight: 700; font-size: clamp(0.8rem, 1.1vw, 1rem); line-height: 1.12; letter-spacing: -0.02em; color: hsl(var(--h) 30% 92% / 0.92); display: -webkit-box; -webkit-line-clamp: 4; line-clamp: 4; -webkit-box-orient: vertical; overflow: hidden; }
  .backdrop .fallback, .thumb .fallback { align-items: center; justify-content: center; }
</style>
