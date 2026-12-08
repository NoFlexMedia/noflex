<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowDown from "phosphor-svelte/lib/ArrowDown";
  import ArrowUp from "phosphor-svelte/lib/ArrowUp";
  import Check from "phosphor-svelte/lib/Check";
  import { choiceOf, choices, emptyFilter, regionName, SORTS } from "$lib/discoverFilter.svelte.js";
  import { discovery } from "$lib/requests.svelte.js";
  import { mediaUrl } from "$lib/tokens.js";
  import Chip from "$components/ui/Chip.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import Select from "$components/ui/Select.svelte";
  import ChoiceSearch from "./ChoiceSearch.svelte";

  /**
   * Every filter Discover has, applied as it changes: `onchange(next)`
   * writes the URL and the grid follows. A side sheet on wide screens, a
   * bottom sheet on phones. `total` is the provider's count, when it gives one.
   */
  let { open = $bindable(false), filter, onchange, total = null, loading = false } = $props();

  let phone = $state(false);
  $effect(() => {
    const query = matchMedia("(max-width: 720px)");
    phone = query.matches;
    const follow = () => (phone = query.matches);
    query.addEventListener("change", follow);
    return () => query.removeEventListener("change", follow);
  });

  const set = (patch) => onchange({ ...filter, ...patch });
  let series = $derived(filter.kind === "SERIES");

  // Lists the provider answers whole, read once per kind the sheet is opened on.
  let genres = $state.raw([]);
  let services = $state.raw([]);
  let languages = $state.raw([]);
  let allServices = $state(false);
  $effect(() => {
    if (!open) return;
    const kind = filter.kind;
    choices(kind, "GENRE").then((list) => { if (kind === filter.kind) genres = list; }, () => {});
    choices(kind, "STREAMING_SERVICE").then((list) => { if (kind === filter.kind) services = list; }, () => {});
    choices(kind, "LANGUAGE").then((list) => (languages = list), () => {});
  });
  let shownServices = $derived(allServices ? services : services.slice(0, 15));
  let languageItems = $derived([{ value: "", label: "Any language" }, ...languages.map((language) => ({ value: language.id, label: language.name }))]);

  const toggle = (key, id) => set({ [key]: filter[key].includes(id) ? filter[key].filter((other) => other !== id) : [...filter[key], id] });
  const whole = (value, max) => {
    const n = Math.round(Number(value));
    return String(value).trim() === "" || !Number.isFinite(n) || n <= 0 ? null : Math.min(n, max);
  };

  // The slider moves freely; the filter changes where it lands.
  let ratingPreview = $state(null);
  let rating = $derived(ratingPreview ?? filter.minRating ?? 0);

  function switchKind(kind) {
    // Genre and service ids differ between kinds; keep what carries over.
    onchange({ ...filter, kind, genres: [], services: [], networks: kind === "SERIES" ? filter.networks : [] });
  }

  let count = $derived(total == null ? null : total.toLocaleString());
</script>

<Dialog bind:open title="Filters" description={count == null ? null : `${count} ${total === 1 ? "title" : "titles"}`} variant={phone ? "bottom" : "sheet"} width={phone ? 640 : 440}>
  <div class="sections">
    <section>
      <h3>Show</h3>
      <Segmented label="Kind" value={filter.kind} items={[{ value: "MOVIE", label: "Films" }, { value: "SERIES", label: "Series" }]} onchange={switchKind} />
    </section>

    <section>
      <h3>Sort by</h3>
      <div class="row">
        <div class="grow"><Select label="Sort by" value={filter.sort} items={SORTS.map((sort) => ({ value: sort.value, label: sort.label }))} onchange={(sort) => set({ sort })} /></div>
        <button class="btn sm outline" aria-pressed={filter.ascending} onclick={() => set({ ascending: !filter.ascending })}>
          {#if filter.ascending}<ArrowUp size={15} />{filter.sort === "TITLE" ? "A to Z" : filter.sort === "RELEASE_DATE" ? "Oldest first" : "Lowest first"}{:else}<ArrowDown size={15} />{filter.sort === "TITLE" ? "Z to A" : filter.sort === "RELEASE_DATE" ? "Newest first" : "Highest first"}{/if}
        </button>
      </div>
    </section>

    <section>
      <div class="head">
        <h3>Genres</h3>
        {#if filter.genres.length > 1}
          <Segmented size="sm" label="Match" value={filter.allGenres ? "ALL" : "ANY"} items={[{ value: "ANY", label: "Any" }, { value: "ALL", label: "All" }]} onchange={(match) => set({ allGenres: match === "ALL" })} />
        {/if}
      </div>
      <div class="chips">
        {#each genres as genre (genre.id)}
          {@const on = filter.genres.includes(genre.id)}
          <Chip label={genre.name} icon={on ? Check : undefined} size="regular" selected={on} onclick={() => toggle("genres", genre.id)} />
        {:else}
          {#each Array(10) as _}<span class="skeleton choice-skel"></span>{/each}
        {/each}
      </div>
    </section>

    <section>
      <h3>{series ? "First aired" : "Released"}</h3>
      <div class="pair">
        <label class="field">From<input type="date" value={filter.from ?? ""} max={filter.to ?? undefined} onchange={(event) => set({ from: event.currentTarget.value || null })} /></label>
        <label class="field">To<input type="date" value={filter.to ?? ""} min={filter.from ?? undefined} onchange={(event) => set({ to: event.currentTarget.value || null })} /></label>
      </div>
    </section>

    <section>
      <h3>Rating</h3>
      <label class="range">
        <span>{#if rating > 0}At least <strong class="tabular">{rating}</strong> out of 10{:else}Any rating{/if}</span>
        <input type="range" min="0" max="9.5" step="0.5" value={filter.minRating ?? 0} aria-label="Minimum rating" oninput={(event) => (ratingPreview = Number(event.currentTarget.value))} onchange={(event) => { ratingPreview = null; set({ minRating: Number(event.currentTarget.value) || null }); }} />
      </label>
      <label class="field inline">At least<input type="number" min="0" step="10" inputmode="numeric" value={filter.minVotes ?? ""} placeholder="Any" onchange={(event) => set({ minVotes: whole(event.currentTarget.value, 100000) })} />votes</label>
    </section>

    <section>
      <h3>{series ? "Episode runtime" : "Runtime"}</h3>
      <div class="pair">
        <label class="field">Shortest<span class="unit"><input type="number" min="0" max="1000" inputmode="numeric" placeholder="Any" value={filter.minRuntime ?? ""} onchange={(event) => set({ minRuntime: whole(event.currentTarget.value, 1000) })} />min</span></label>
        <label class="field">Longest<span class="unit"><input type="number" min="0" max="1000" inputmode="numeric" placeholder="Any" value={filter.maxRuntime ?? ""} onchange={(event) => set({ maxRuntime: whole(event.currentTarget.value, 1000) })} />min</span></label>
      </div>
    </section>

    <section>
      <h3>Original language</h3>
      <Select label="Original language" value={filter.language ?? ""} items={languageItems} onchange={(language) => set({ language: language || null })} />
    </section>

    <section>
      <div class="head">
        <h3>Streaming on</h3>
        <span class="aside">In {regionName(discovery.region)}</span>
      </div>
      <div class="services">
        {#each shownServices as service (service.id)}
          {@const on = filter.services.includes(service.id)}
          <button class="service" class:on aria-pressed={on} title={service.name} aria-label={service.name} onclick={() => toggle("services", service.id)}>
            {#if service.imageUrl}<img src={mediaUrl(service.imageUrl)} alt="" loading="lazy" />{:else}<span>{service.name.slice(0, 1)}</span>{/if}
            {#if on}<span class="tick"><Check size={11} weight="bold" /></span>{/if}
          </button>
        {:else}
          {#each Array(10) as _}<span class="skeleton service-skel"></span>{/each}
        {/each}
      </div>
      {#each filter.services.filter((id) => !shownServices.some((service) => service.id === id)) as id (id)}
        <Chip label={choiceOf(filter.kind, "STREAMING_SERVICE", id)?.name ?? "…"} size="regular" selected onclick={() => toggle("services", id)} />
      {/each}
      {#if services.length > 15}
        <button class="btn ghost sm more" onclick={() => (allServices = !allServices)}>{allServices ? "Show fewer" : `Show all ${services.length}`}</button>
      {/if}
    </section>

    <section>
      <h3>Studios</h3>
      <ChoiceSearch kind={filter.kind} facet="STUDIO" featured label="Find a studio" placeholder="Find a studio" selected={filter.studios} onchange={(studios) => set({ studios })} />
    </section>

    {#if series}
      <section>
        <h3>Networks</h3>
        <ChoiceSearch kind={filter.kind} facet="NETWORK" featured label="Find a network" placeholder="Find a network" selected={filter.networks} onchange={(networks) => set({ networks })} />
      </section>
    {/if}

    <section>
      <h3>Keywords</h3>
      <ChoiceSearch kind={filter.kind} facet="KEYWORD" label="Find a keyword" placeholder="Time travel, heist, based on a novel…" selected={filter.keywords} onchange={(keywords) => set({ keywords })} />
    </section>
  </div>

  {#snippet footer()}
    <button class="btn ghost" onclick={() => onchange({ ...emptyFilter(filter.kind), sort: filter.sort, ascending: filter.ascending })}>Clear all</button>
    <button class="btn primary" onclick={() => (open = false)}>
      {#if loading}<span class="spinner sm"></span>{/if}
      {count == null ? "Show titles" : total === 0 ? "No titles match" : `Show ${count} ${total === 1 ? "title" : "titles"}`}
    </button>
  {/snippet}
</Dialog>

<style>
  .sections { display: grid; gap: 26px; padding-bottom: 6px; }
  section { display: grid; gap: 10px; min-width: 0; }
  h3 { font-size: 0.78rem; font-weight: 650; letter-spacing: 0.08em; text-transform: uppercase; color: var(--text-3); }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 12px; min-height: 28px; }
  .aside { font-size: 0.8rem; color: var(--text-3); }
  .row { display: flex; align-items: center; gap: 8px; }
  .grow { flex: 1; min-width: 0; display: grid; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .choice-skel { width: 84px; height: 30px; border-radius: 99px; }
  .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
  .field.inline { display: flex; align-items: center; gap: 8px; font-weight: 500; }
  .field.inline input { width: 140px; }
  .unit { display: flex; align-items: center; gap: 8px; color: var(--text-3); font-weight: 500; }
  .unit input { flex: 1; min-width: 0; }
  .range { display: grid; gap: 10px; font-size: 0.88rem; color: var(--text-2); }
  .range input { width: 100%; accent-color: var(--accent); }
  .services { display: grid; grid-template-columns: repeat(auto-fill, minmax(52px, 1fr)); gap: 10px; }
  .service { position: relative; aspect-ratio: 1; border-radius: 22%; overflow: hidden; background: var(--surface-2); outline: 2px solid transparent; outline-offset: 2px; opacity: 0.72; transition: opacity var(--t), outline-color var(--t), transform var(--t) var(--ease-spring); }
  .service:hover { opacity: 1; }
  .service:active { transform: scale(0.92); }
  .service.on { opacity: 1; outline-color: var(--accent); }
  .service img { width: 100%; height: 100%; object-fit: cover; }
  .service > span:not(.tick) { display: grid; place-items: center; height: 100%; font-weight: 700; color: var(--text-3); }
  .tick { position: absolute; right: 3px; bottom: 3px; display: grid; place-items: center; width: 18px; height: 18px; border-radius: 50%; background: var(--accent); color: var(--accent-ink); }
  .service-skel { aspect-ratio: 1; border-radius: 22%; }
  .more { justify-self: start; }
</style>
