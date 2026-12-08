<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import BookOpen from "phosphor-svelte/lib/BookOpen";
  import Books from "phosphor-svelte/lib/Books";
  import CardsThree from "phosphor-svelte/lib/CardsThree";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import Check from "phosphor-svelte/lib/Check";
  import CheckCircle from "phosphor-svelte/lib/CheckCircle";
  import ClockCounterClockwise from "phosphor-svelte/lib/ClockCounterClockwise";
  import DotsThree from "phosphor-svelte/lib/DotsThree";
  import DownloadSimple from "phosphor-svelte/lib/DownloadSimple";
  import Headphones from "phosphor-svelte/lib/Headphones";
  import Heart from "phosphor-svelte/lib/Heart";
  import Info from "phosphor-svelte/lib/Info";
  import Link from "phosphor-svelte/lib/Link";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import Plus from "phosphor-svelte/lib/Plus";
  import Star from "phosphor-svelte/lib/Star";
  import { DropdownMenu } from "bits-ui";
  import { BookExtrasStore, BookSeriesStore, CollectionMenuStore, MediaFilesStore, PlaylistMenuStore, ServerInfoStore } from "$houdini";
  import { tilt } from "$lib/actions/index.js";
  import { audiobook, listen, seek } from "$lib/audiobook.svelte.js";
  import { bookDate, chaptersOf, credited, fileFormat, formatLabel, isbnLabel, kindLabel, length, markWords, positionValue, readable, readFraction, readingOrder, seriesLine, timeLeft, timeline, totalMs } from "$lib/books.js";
  import { bytes, count } from "$lib/format.js";
  import { fetchQuery, refetch } from "$lib/graphql.js";
  import { ambientColor, pickImage } from "$lib/images.js";
  import { servers } from "$lib/servers.svelte.js";
  import { app } from "$lib/session.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { ambient } from "$lib/ui.svelte.js";
  import { addToLibraryCollection, addToPlaylist, copyLink, RESUME_AFTER_MS, resumeAt, setWatched, toggleFavorite as flipFavorite } from "$lib/workActions.svelte.js";
  import { languageName, timecode } from "$format";
  import Artwork from "$components/Artwork.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import AdminSheet from "$components/detail/AdminSheet.svelte";
  import Attributions from "$components/detail/Attributions.svelte";
  import NewListDialog from "$components/detail/NewListDialog.svelte";
  import Chip from "$components/ui/Chip.svelte";
  import Menu from "$components/ui/Menu.svelte";
  import MenuItem from "$components/ui/MenuItem.svelte";
  import Tip from "$components/ui/Tip.svelte";
  import ChapterList from "./ChapterList.svelte";

  /** `work` and `editions` are the title page's `WorkDetail`; `onchanged` reads it again. */
  let { work, editions, onchanged } = $props();

  let audio = $derived(work.kind === "AUDIO_BOOK");
  let manageable = $derived(app.viewer.isAdmin && !servers.active);
  let userData = $derived(work.userData);

  // ---- the edition shown, and its files ------------------------------------------
  let editionId = $state("");
  $effect(() => { if (!editions.some((edition) => edition.id === editionId)) editionId = editions[0]?.id ?? ""; });
  let edition = $derived(editions.find((item) => item.id === editionId));
  let book = $derived(edition?.book ?? null);
  const media = new MediaFilesStore();
  $effect(() => { if (editionId) fetchQuery(media, { edition: editionId, bestFor: null }); });
  let files = $derived(editionId && $media.variables?.edition === editionId ? $media.data?.mediaFiles ?? [] : []);
  let parts = $derived(audio ? timeline(files) : []);
  let runtimeMs = $derived((audio && totalMs(parts)) || edition?.runtimeMs || work.runtimeMs || 0);
  let chapters = $derived(audio ? chaptersOf(edition?.chapters, parts) : []);
  let readableFile = $derived(audio ? null : readingOrder(files).find((file) => readable(fileFormat(file))) ?? null);

  // ---- what only a book's page asks for ------------------------------------------
  const extras = new BookExtrasStore();
  $effect(() => { fetchQuery(extras, { id: work.id }); });
  let extra = $derived($extras.data?.work?.id === work.id ? $extras.data.work : null);
  let places = $derived(extra?.bookSeries ?? []);
  let otherFormats = $derived(extra?.otherFormats ?? []);
  let publisherTag = $derived(extra?.tags.find((tag) => tag.namespace === "publisher")?.display);

  // The first series' other books, in their order.
  const seriesStore = new BookSeriesStore();
  let firstSeries = $derived(places[0]?.series.id);
  $effect(() => { if (firstSeries) fetchQuery(seriesStore, { id: firstSeries }); });
  let seriesBooks = $derived.by(() => {
    const tag = $seriesStore.data?.tag;
    if (!tag || tag.id !== firstSeries) return [];
    const placeIn = (item) => item.bookSeries.find((place) => place.series.id === tag.id)?.position;
    return tag.works.nodes.map((item) => ({ work: item, position: placeIn(item) })).sort((a, b) => positionValue(a.position) - positionValue(b.position) || a.work.title.localeCompare(b.work.title));
  });

  // Whichever server this title is on decides.
  const info = new ServerInfoStore();
  $effect(() => { fetchQuery(info); });
  let downloadsAllowed = $derived($info.data?.serverInfo.downloadsAllowed ?? true);

  const playlists = new PlaylistMenuStore();
  $effect(() => { fetchQuery(playlists); });
  const collections = new CollectionMenuStore();
  $effect(() => { if (manageable && work.libraryId) fetchQuery(collections, { library: work.libraryId }); });

  let cover = $derived(pickImage(work.images, "poster"));
  $effect(() => {
    if (!cover) { ambient.color = null; return; }
    let stale = false;
    ambientColor(cover).then((color) => { if (!stale) ambient.color = color; });
    return () => { stale = true; ambient.color = null; };
  });

  // ---- who and what -----------------------------------------------------------------
  let credits = $derived(work.credits ?? []);
  let authors = $derived(credited(credits, "Author"));
  let narrators = $derived(credited(credits, "Narrator"));
  const OTHER_ROLES = [["Translator", "Translated by"], ["Editor", "Edited by"], ["Illustrator", "Illustrated by"]];
  let otherCredits = $derived(OTHER_ROLES.map(([role, label]) => ({ label, people: credited(credits, role) })).filter((group) => group.people.length));
  let genres = $derived((work.tags ?? []).filter((tag) => tag.namespace === "genre").map((tag) => tag.display));
  let parental = $derived((work.tags ?? []).find((tag) => tag.namespace === "parental")?.display);
  let publisher = $derived(book?.publisher ?? publisherTag);
  let firstPublished = $derived(bookDate(work.releaseDate) || (work.year ? String(work.year) : ""));
  let editionDate = $derived(bookDate(book?.releaseDate));
  let words = $derived(markWords(work));

  // ---- where the viewer is ------------------------------------------------------------
  let fraction = $derived(readFraction(userData));
  let resumeMs = $derived(audio ? resumeAt(userData) : 0);
  let listening = $derived(audio && audiobook.current?.work.id === work.id);
  let livePosition = $derived(listening ? audiobook.positionMs : resumeMs);
  let heard = $derived(audio && runtimeMs && livePosition ? Math.min(1, livePosition / runtimeMs) : 0);
  let progress = $derived(audio ? heard : fraction ?? 0);
  let primaryLabel = $derived.by(() => {
    if (audio) {
      if (listening) return audiobook.playing ? "Listening now" : "Resume";
      if (userData?.played) return "Listen again";
      return resumeMs > RESUME_AFTER_MS ? `Resume from ${timecode(resumeMs)}` : "Listen";
    }
    if (userData?.played) return "Read again";
    return fraction != null ? "Continue reading" : "Read";
  });
  let preparing = $derived(audiobook.preparing === work.id);

  function primary(fromStart = false) {
    if (audio) return listen(work, { editionId, fromStart });
  }
  let readHref = $derived(readableFile ? `/read/${work.id}?file=${readableFile.id}${userData?.played ? "&restart=1" : ""}` : null);

  let heartBurst = $state(0);
  function toggleFavorite() {
    if (!userData?.favorite) heartBurst++;
    flipFavorite(work);
  }
  let donePop = $state(0);
  async function markDone(done) {
    if (done) donePop++;
    if (done && listening) audiobook.positionMs = runtimeMs;
    await setWatched(work, done);
  }

  let expanded = $state(false);
  let adminOpen = $state(false);
  let newList = $state({ open: false, kind: "playlist" });

  function editionLabel(item) {
    if (audio) return item.name;
    return item.book?.editionTitle || item.book?.publisher || item.name;
  }
  function editionDetail(item) {
    const parts = audio
      ? [item.runtimeMs ? length(item.runtimeMs) : "", item.book?.abridged ? "Abridged" : "", item.book?.dramatized ? "Full cast" : ""]
      : [formatLabel(item.book?.format), item.book?.pageCount ? `${item.book.pageCount} pages` : "", item.book?.language ? languageName(item.book.language) : ""];
    return parts.filter(Boolean).join(" · ");
  }
</script>

<div class="page detail book-page" class:audio>
  <div class="layout">
    <div class="cover-col">
      <div class="cover" class:square={audio} use:tilt={5} data-morph="title">
        <Artwork {work} kind="poster" width={340} eager contain={audio} />
      </div>
      {#if otherFormats.length}
        <div class="also">
          {#each otherFormats as other (other.id)}
            <a href="/works/{other.id}" class="also-link">
              {#if other.kind === "AUDIO_BOOK"}<Headphones size={17} />{:else}<BookOpen size={17} />{/if}
              <span><small>Also as {other.kind === "AUDIO_BOOK" ? "an audiobook" : "an ebook"}</small><strong>{other.title}</strong></span>
              <CaretRight size={15} />
            </a>
          {/each}
        </div>
      {/if}
    </div>

    <section class="info">
      <p class="eyebrow">
        {kindLabel(work.kind)}{#if work.metadataStatus === "UNCONFIRMED" && !work.indexing}{" · "}<span class="unconfirmed">Unconfirmed match</span>{/if}
      </p>
      {#if places.length}
        <p class="series-line">
          {#each places as place, index (place.series.id)}{index ? " · " : ""}<a href="/book-series/{place.series.id}">{seriesLine(place)}</a>{/each}
        </p>
      {/if}
      <h1>{work.title}</h1>
      {#if book?.subtitle}<p class="subtitle">{book.subtitle}</p>{/if}
      {#if authors.length}
        <p class="byline">by {#each authors as person, index (person.personId)}{index ? (index === authors.length - 1 ? " and " : ", ") : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}</p>
      {/if}
      {#if audio && narrators.length}
        <p class="byline narrated">Read by {#each narrators as person, index (person.personId)}{index ? (index === narrators.length - 1 ? " and " : ", ") : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}</p>
      {/if}

      <div class="meta">
        {#if work.communityRating}<span class="rating"><Star size={14} weight="fill" />{work.communityRating.toFixed(1)}</span>{/if}
        {#each [firstPublished, audio ? (runtimeMs ? length(runtimeMs) : "") : book?.pageCount ? `${count(book.pageCount)} pages` : "", languageName(book?.language)].filter(Boolean) as part}<span class="part">{part}</span>{/each}
        {#if book?.abridged === true}<Chip label="Abridged" shape="square" look="outline" />{:else if audio && book?.abridged === false}<Chip label="Unabridged" shape="square" look="outline" />{/if}
        {#if book?.dramatized}<Chip label="Full cast" shape="square" look="outline" />{/if}
        {#if book?.format}<Chip label={formatLabel(book.format)} shape="square" look="outline" />{/if}
        {#if parental}<Chip label={parental} shape="square" look="outline" />{/if}
      </div>
      {#if genres.length}<p class="genres">{genres.join(" · ")}</p>{/if}

      {#if work.overview}
        <button class="overview" class:expanded onclick={() => (expanded = !expanded)} aria-expanded={expanded}>
          <span class:clamp-5={!expanded}>{work.overview}</span>
        </button>
      {/if}

      <div class="actions">
        <div class="play-wrap">
          {#if audio}
            <button class="btn light lg play" onclick={() => (listening ? (audiobook.expanded = true) : primary())} disabled={!parts.length || preparing}>
              {#if preparing}<span class="spinner sm"></span>{:else if listening && audiobook.playing}<span class="eq" aria-hidden="true"><i></i><i></i><i></i></span>{:else}<Headphones size={19} weight="fill" />{/if}
              {primaryLabel}
            </button>
          {:else if readHref}
            <a class="btn light lg play" href={readHref}><BookOpen size={19} weight="fill" />{primaryLabel}{#if fraction != null}<span class="pct">{Math.round(fraction * 100)}%</span>{/if}</a>
          {:else}
            <button class="btn light lg play" disabled><BookOpen size={19} />{files.length ? "Download to read" : "Read"}</button>
          {/if}
          {#if progress > 0 && !userData?.played}<span class="play-progress"><span style:width="{progress * 100}%"></span></span>{/if}
        </div>
        {#if audio && resumeMs > RESUME_AFTER_MS && !listening}
          <Tip text="Listen from the beginning">{#snippet children(props)}<button {...props} class="icon-btn glass lg-icon" aria-label="Listen from the beginning" onclick={() => primary(true)}><ClockCounterClockwise size={20} /></button>{/snippet}</Tip>
        {:else if !audio && fraction != null && readableFile}
          <Tip text="Start from the beginning">{#snippet children(props)}<a {...props} class="icon-btn glass lg-icon" aria-label="Start from the beginning" href="/read/{work.id}?file={readableFile.id}&restart=1"><ClockCounterClockwise size={20} /></a>{/snippet}</Tip>
        {/if}
        <Tip text={userData?.favorite ? "Remove from favorites" : "Add to favorites"}>
          {#snippet children(props)}
            <button {...props} class="icon-btn glass lg-icon heart" class:on={userData?.favorite} aria-pressed={userData?.favorite} aria-label="Favorite" onclick={toggleFavorite}>
              {#key heartBurst}<span class="burst" class:go={heartBurst > 0}></span>{/key}
              <Heart size={20} weight={userData?.favorite ? "fill" : "regular"} />
            </button>
          {/snippet}
        </Tip>
        <Tip text={userData?.played ? words.undo : words.done}>
          {#snippet children(props)}<button {...props} class="icon-btn glass lg-icon done-btn" class:on={userData?.played} aria-pressed={userData?.played} aria-label={audio ? "Finished" : "Read"} onclick={() => markDone(!userData?.played)}>{#key donePop}<span class="pop" class:go={donePop > 0}>{#if userData?.played}<CheckCircle size={20} />{:else}<Check size={20} />{/if}</span>{/key}</button>{/snippet}
        </Tip>
        <Menu width={290} align="start">
          {#snippet trigger(props)}<button {...props} class="icon-btn glass lg-icon" aria-label="More actions"><DotsThree size={20} weight="bold" /></button>{/snippet}
          {#if userData && !userData.played && (userData.positionMs > 0 || userData.bookProgress > 0)}
            <MenuItem icon={ArrowCounterClockwise} detail="Clears your progress" onSelect={() => markDone(false)}>{words.undo}</MenuItem>
            <div class="nf-menu-sep"></div>
          {/if}
          <DropdownMenu.Sub>
            <DropdownMenu.SubTrigger class="nf-menu-item"><CardsThree size={17} /><span>Add to playlist</span><CaretRight size={15} /></DropdownMenu.SubTrigger>
            <DropdownMenu.Portal>
              <DropdownMenu.SubContent class="nf-menu" sideOffset={6} collisionPadding={12} style="--menu-w: 240px">
                {#each $playlists.data?.playlists.edges.map((edge) => edge.node) ?? [] as playlist (playlist.id)}<MenuItem onSelect={() => addToPlaylist(work.id, playlist)}>{playlist.title}</MenuItem>{:else}<div class="nf-menu-label">No playlists yet</div>{/each}
                <div class="nf-menu-sep"></div>
                <MenuItem icon={Plus} onSelect={() => (newList = { open: true, kind: "playlist" })}>New playlist…</MenuItem>
              </DropdownMenu.SubContent>
            </DropdownMenu.Portal>
          </DropdownMenu.Sub>
          {#if manageable}
            <DropdownMenu.Sub>
              <DropdownMenu.SubTrigger class="nf-menu-item"><Books size={17} /><span>Add to collection</span><CaretRight size={15} /></DropdownMenu.SubTrigger>
              <DropdownMenu.Portal>
                <DropdownMenu.SubContent class="nf-menu" sideOffset={6} collisionPadding={12} style="--menu-w: 240px">
                  {#each $collections.data?.collections.edges.map((edge) => edge.node).filter((collection) => !collection.pluginId) ?? [] as collection (collection.id)}<MenuItem onSelect={() => addToLibraryCollection(work.id, collection)}>{collection.title}</MenuItem>{:else}<div class="nf-menu-label">No collections in this library</div>{/each}
                  <div class="nf-menu-sep"></div>
                  <MenuItem icon={Plus} onSelect={() => (newList = { open: true, kind: "collection" })}>New collection…</MenuItem>
                </DropdownMenu.SubContent>
              </DropdownMenu.Portal>
            </DropdownMenu.Sub>
          {/if}
          <MenuItem icon={Link} onSelect={() => copyLink(location.href)}>Copy link</MenuItem>
          {#if manageable}
            <div class="nf-menu-sep"></div>
            <MenuItem icon={PencilSimple} onSelect={() => (adminOpen = true)}>Edit, identify & manage…</MenuItem>
          {/if}
        </Menu>
      </div>
      {#if audio && listening}
        <p class="left">{timeLeft(runtimeMs - audiobook.positionMs)}{audiobook.rate !== 1 ? ` at ${audiobook.rate}×` : ""}</p>
      {:else if audio && resumeMs > 0 && !userData?.played && runtimeMs}
        <p class="left">{timeLeft(runtimeMs - resumeMs)}</p>
      {/if}

      {#if editions.length > 1}
        <div class="choice" role="radiogroup" aria-label={audio ? "Recording" : "Edition"}>
          <span class="eyebrow">{audio ? "Recording" : "Edition"}</span>
          {#each editions as item (item.id)}
            <Chip label={editionLabel(item)} detail={editionDetail(item) || undefined} size="regular" role="radio" aria-checked={item.id === editionId} selected={item.id === editionId} onclick={() => (editionId = item.id)} />
          {/each}
        </div>
      {:else if !editions.length}
        <p class="note"><Info size={16} />No files are attached to this {audio ? "audiobook" : "book"} yet.</p>
      {/if}
    </section>
  </div>

  {#if audio && chapters.length}
    <section class="section chapters-section">
      <div class="section-head"><h2>Chapters</h2><span class="faint">{chapters.length} · {length(runtimeMs)}{#if edition?.chaptersSource === "MANUAL"}{" · set by hand"}{/if}</span></div>
      <ChapterList {chapters} total={runtimeMs} current={listening ? audiobook.positionMs : null} heard={listening ? null : resumeMs} onpick={(ms) => (listening ? seek(ms) : listen(work, { editionId, positionMs: ms }))} />
    </section>
  {/if}

  {#if seriesBooks.length > 1}
    <section class="section series-section">
      <div class="section-head">
        <h2>{places[0].series.display}</h2>
        <a class="see-all" href="/book-series/{firstSeries}">See the series<CaretRight size={14} /></a>
      </div>
      <div class="series-row stagger">
        {#each seriesBooks as entry, index (entry.work.id)}
          <div class="series-item" class:here={entry.work.id === work.id} style:--i={index}>
            <span class="number">{entry.position ? `Book ${entry.position}` : " "}</span>
            <WorkCard work={entry.work} key="series:{entry.work.id}" width={150} meta={entry.work.id === work.id ? "This book" : ""} />
          </div>
        {/each}
      </div>
    </section>
  {/if}

  <section class="section about">
    <div class="section-head"><h2>Details</h2></div>
    <dl class="facts">
      {#if authors.length}<div><dt>{authors.length > 1 ? "Authors" : "Author"}</dt><dd>{#each authors as person, index (person.personId)}{index ? ", " : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}</dd></div>{/if}
      {#if audio && narrators.length}<div><dt>{narrators.length > 1 ? "Narrators" : "Narrator"}</dt><dd>{#each narrators as person, index (person.personId)}{index ? ", " : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}</dd></div>{/if}
      {#each otherCredits as group (group.label)}<div><dt>{group.label}</dt><dd>{#each group.people as person, index (person.personId)}{index ? ", " : ""}<a href="/people/{person.personId}">{person.name}</a>{/each}</dd></div>{/each}
      {#if places.length}<div><dt>Series</dt><dd>{#each places as place, index (place.series.id)}{index ? ", " : ""}<a href="/book-series/{place.series.id}">{seriesLine(place)}</a>{/each}</dd></div>{/if}
      {#if publisher}<div><dt>Publisher</dt><dd>{publisher}{#if book?.imprint && book.imprint !== publisher}<small>{book.imprint}</small>{/if}</dd></div>{/if}
      {#if firstPublished}<div><dt>First published</dt><dd>{firstPublished}</dd></div>{/if}
      {#if editionDate && editionDate !== firstPublished}<div><dt>{audio ? "This recording" : "This edition"}</dt><dd>{editionDate}{#if book?.editionTitle}<small>{book.editionTitle}</small>{/if}</dd></div>{/if}
      {#if book?.language}<div><dt>Language</dt><dd>{languageName(book.language)}</dd></div>{/if}
      {#if audio && runtimeMs}<div><dt>Length</dt><dd>{length(runtimeMs)}{#if book?.abridged != null}<small>{book.abridged ? "Abridged" : "Unabridged"}</small>{/if}</dd></div>{/if}
      {#if !audio && book?.pageCount}<div><dt>Pages</dt><dd>{count(book.pageCount)}</dd></div>{/if}
      {#if book?.isbn}<div><dt>ISBN</dt><dd class="code">{isbnLabel(book.isbn)}</dd></div>{/if}
      {#if book?.asin}<div><dt>ASIN</dt><dd class="code">{book.asin}</dd></div>{/if}
    </dl>
  </section>

  {#if files.length}
    <section class="section files-section">
      <div class="section-head"><h2>{audio ? (parts.length > 1 ? "Files" : "File") : "Formats"}</h2>{#if audio && parts.length > 1}<span class="faint">{parts.length} parts · {bytes(files.reduce((sum, file) => sum + file.sizeBytes, 0))}</span>{/if}</div>
      <ul class="files stagger">
        {#each audio ? files : readingOrder(files) as file, index (file.id)}
          {@const format = fileFormat(file)}
          <li style:--i={Math.min(index, 14)}>
            <Chip label={formatLabel(format)} shape="square" look="outline" />
            <span class="name"><strong>{audio && parts.length > 1 ? `Part ${file.partIndex + 1}` : file.path.split("/").pop()}</strong><small>{bytes(file.sizeBytes)}{#if audio && parts[index]?.durationMs}{" · "}{length(parts[index].durationMs)}{/if}</small></span>
            {#if !audio && readable(format)}<a class="btn sm" href="/read/{work.id}?file={file.id}"><BookOpen size={15} />Read</a>{/if}
            {#if downloadsAllowed && file.fileUrl}
              <a class="btn sm ghost" href={mediaUrl(file.fileUrl)} download={file.path.split("/").pop()}><DownloadSimple size={15} />Download</a>
            {/if}
          </li>
        {/each}
      </ul>
      {#if !audio && !files.some((file) => readable(fileFormat(file)))}
        <p class="note"><Info size={16} />{formatLabel(fileFormat(files[0]))} opens in an ebook app; download it to read.</p>
      {/if}
    </section>
  {/if}

  {#if work.ratings?.length}
    <section class="section ratings">
      <div class="section-head"><h2>Ratings</h2></div>
      <div class="scores">
        {#each work.ratings as rating (rating.source)}
          <div class="score">
            <strong class="tabular">{rating.display}{#if rating.outOf}<small>{rating.outOf}</small>{/if}</strong>
            <span class="stars" role="img" aria-label="{rating.display}{rating.outOf ?? ''} on {rating.name}"><span class="meter" style:width="{rating.normalized * 10}%"></span></span>
            <span class="faint">{rating.name}{#if rating.votes}{" · "}{count(rating.votes)} ratings{/if}</span>
          </div>
        {/each}
      </div>
    </section>
  {/if}

  <Attributions attributions={work.attributions} />
</div>

<NewListDialog bind:open={newList.open} kind={newList.kind} {work} onadded={() => refetch(playlists)} />
{#if manageable}
  <AdminSheet bind:open={adminOpen} {work} {edition} media={files[0] ?? null} onremoved={() => { onchanged?.(); refetch(media); }} />
{/if}

<style>
  .book-page { padding-top: calc(var(--topbar-h) + clamp(20px, 6vh, 72px)); }
  .layout { display: grid; grid-template-columns: clamp(190px, 22vw, 320px) minmax(0, 1fr); gap: clamp(28px, 4.5vw, 64px); align-items: start; }
  .cover-col { display: grid; gap: 16px; position: sticky; top: calc(var(--topbar-h) + 20px); }
  .cover { border-radius: var(--r); box-shadow: 0 50px 90px -30px rgb(0 0 0 / 0.95), 0 0 0 1px rgb(255 255 255 / 0.07); transform: perspective(900px) rotateX(var(--rx, 0deg)) rotateY(var(--ry, 0deg)); transition: transform 600ms var(--ease-out); }
  .cover:global([data-tilting]) { transition: transform 120ms linear; }
  .cover :global(.art) { border-radius: var(--r); }
  /* An audiobook's cover is square: it shows whole, rather than cut to a poster. */
  .cover.square :global(.art.poster) { aspect-ratio: 1; }
  .also { display: grid; gap: 6px; }
  .also-link { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 10px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); color: var(--text-2); transition: background var(--t), color var(--t), transform var(--t-release) var(--ease-spring); }
  .also-link:hover { background: var(--surface-2); color: var(--text); }
  .also-link:active { transform: scale(var(--press)); }
  .also-link span { display: grid; min-width: 0; }
  .also-link small { font-size: 0.74rem; color: var(--text-3); }
  .also-link strong { font-size: 0.86rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--text); }
  .info { display: grid; gap: 12px; max-width: 820px; }
  .unconfirmed { color: var(--warning); }
  .series-line { font-size: 0.92rem; font-weight: 600; color: var(--accent); margin-bottom: -4px; }
  .series-line a:hover { text-decoration: underline; text-underline-offset: 3px; }
  h1 { font-size: clamp(2rem, 4.2vw, 3.5rem); font-weight: 750; letter-spacing: -0.04em; line-height: 1.02; text-wrap: balance; animation: fade-up 600ms var(--ease-out) both; }
  .subtitle { font-size: clamp(1.05rem, 1.6vw, 1.3rem); color: var(--text-2); font-weight: 500; letter-spacing: -0.015em; margin-top: -4px; text-wrap: balance; }
  .byline { font-size: 1rem; color: var(--text-2); }
  .byline a { color: var(--text); font-weight: 600; }
  .byline a:hover { text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
  .narrated { margin-top: -8px; font-size: 0.92rem; }
  .meta { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; color: var(--text-2); font-weight: 550; font-size: 0.92rem; }
  .meta .part + .part::before { content: "·"; margin-right: 14px; color: var(--text-3); }
  .rating { display: inline-flex; align-items: center; gap: 5px; color: var(--warning); }
  .genres { color: var(--text-3); font-size: 0.9rem; margin-top: -4px; }
  .overview { text-align: left; color: var(--text-2); font-size: 1rem; line-height: 1.65; max-width: 700px; cursor: pointer; border-radius: 8px; white-space: pre-line; }
  .overview:hover { color: var(--text); }
  .clamp-5 { display: -webkit-box; -webkit-line-clamp: 5; line-clamp: 5; -webkit-box-orient: vertical; overflow: hidden; }
  .actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; margin-top: 6px; }
  .play-wrap { display: grid; gap: 7px; }
  .play { min-width: 178px; }
  .pct { font-weight: 500; opacity: 0.55; }
  .play-progress { height: 3px; border-radius: 9px; background: rgb(255 255 255 / 0.16); overflow: hidden; margin: 0 18px; }
  .play-progress span { display: block; height: 100%; background: var(--accent); transition: width 600ms var(--ease-out); }
  .left { color: var(--text-3); font-size: 0.86rem; margin-top: -4px; }
  .lg-icon { width: 50px; height: 50px; }
  .heart { position: relative; }
  .heart.on { color: #ff6b8b; }
  .heart :global(svg) { transition: transform 400ms var(--ease-spring); }
  .heart:active :global(svg) { transform: scale(0.8); }
  .burst { position: absolute; inset: 0; border-radius: 50%; pointer-events: none; }
  .burst.go { animation: burst 600ms var(--ease-out); }
  @keyframes burst { 0% { box-shadow: 0 0 0 0 rgb(255 107 139 / 0.7); } 100% { box-shadow: 0 0 0 18px rgb(255 107 139 / 0); } }
  .done-btn.on { color: var(--accent); }
  .pop { display: grid; place-items: center; }
  .pop.go { animation: pop 520ms var(--ease-spring); }
  @keyframes pop { 0% { transform: scale(0.6); } 100% { transform: scale(1); } }
  /* Three bars bouncing: this book is the one playing. */
  .eq { display: inline-flex; align-items: flex-end; gap: 2px; height: 15px; }
  .eq i { width: 3px; height: 100%; border-radius: 2px; background: currentColor; animation: eq 900ms ease-in-out infinite; }
  .eq i:nth-child(2) { animation-delay: -300ms; }
  .eq i:nth-child(3) { animation-delay: -600ms; }
  @keyframes eq { 0%, 100% { transform: scaleY(0.35); } 50% { transform: scaleY(1); } }
  .eq i { transform-origin: bottom; }
  .choice { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-top: 10px; }
  .choice .eyebrow { width: 84px; }
  .note { display: flex; gap: 8px; align-items: center; color: var(--text-3); font-size: 0.9rem; }
  .section { margin-top: 56px; }
  .section-head .faint { font-size: 0.86rem; }
  .see-all { display: inline-flex; align-items: center; gap: 4px; color: var(--text-2); font-size: 0.88rem; font-weight: 600; }
  .see-all:hover { color: var(--text); }
  .series-row { display: grid; grid-auto-flow: column; grid-auto-columns: 150px; gap: 16px; overflow-x: auto; padding: 4px 2px 12px; scrollbar-width: none; scroll-snap-type: x proximity; }
  .series-item { display: grid; gap: 8px; scroll-snap-align: start; }
  .number { font-size: 0.74rem; letter-spacing: 0.08em; text-transform: uppercase; color: var(--text-3); font-weight: 650; }
  .here .number { color: var(--accent); }
  .facts { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 18px 32px; max-width: 980px; }
  .facts dt { font-size: 0.74rem; letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-3); margin-bottom: 4px; }
  .facts dd { display: grid; font-size: 0.94rem; font-weight: 550; }
  .facts dd small { color: var(--text-3); font-weight: 500; font-size: 0.82rem; }
  .facts a:hover { text-decoration: underline; text-underline-offset: 3px; text-decoration-color: var(--text-3); }
  .code { font-variant-numeric: tabular-nums; letter-spacing: 0.02em; user-select: all; }
  .files { display: grid; gap: 4px; max-width: 760px; list-style: none; margin: 0; padding: 0; }
  .files li { display: grid; grid-template-columns: 58px minmax(0, 1fr) auto auto; align-items: center; gap: 12px; padding: 10px 12px; border-radius: var(--r); transition: background var(--t); }
  .files li:hover { background: var(--surface); }
  .name { display: grid; min-width: 0; }
  .name strong { font-size: 0.9rem; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .name small { color: var(--text-3); font-size: 0.8rem; }
  .scores { display: flex; flex-wrap: wrap; gap: 14px; }
  .score { display: grid; gap: 4px; min-width: 170px; padding: 16px 20px; border-radius: var(--r-l); background: var(--surface); border: 1px solid var(--line); font-size: 0.84rem; }
  .score strong { font-size: 1.7rem; font-weight: 700; letter-spacing: -0.03em; line-height: 1.1; }
  .score strong small { font-size: 0.86rem; font-weight: 550; color: var(--text-3); letter-spacing: 0; margin-left: 2px; }
  .stars { height: 4px; border-radius: 9px; background: var(--surface-3); overflow: hidden; }
  .meter { display: block; height: 100%; background: var(--warning); }
  @media (max-width: 759px) {
    .book-page { padding-top: calc(var(--topbar-h) + 12px); }
    .layout { grid-template-columns: 1fr; }
    .cover-col { position: static; width: min(56%, 230px); }
    .audio .cover-col { width: min(70%, 280px); }
    .play-wrap { flex: 1 1 100%; }
    .play { width: 100%; }
    .files li { grid-template-columns: 48px minmax(0, 1fr) auto; }
    .files li .ghost { grid-column: 2 / -1; justify-self: start; }
  }
</style>
