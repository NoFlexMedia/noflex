<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import FilmStrip from "phosphor-svelte/lib/FilmStrip";
  import { graphql } from "$houdini";
  import { failure, fetchQuery } from "$lib/graphql.js";
  import { EFFORTS, ENCODINGS } from "$lib/photos/videoEncoding.js";
  import { attempt } from "$lib/ui.svelte.js";
  import Chip from "$components/ui/Chip.svelte";
  import Segmented from "$components/ui/Segmented.svelte";

  /**
   * What every Photos library may make its storage-saver video copies with:
   * which encodings people may pick, which of them this server's hardware
   * runs, and the most effort they may ask of the processor. People choose
   * in Account → Photos; one who hasn't gets the first allowed that runs.
   */
  const settings = graphql(`
    query PhotoVideoSettings @cache(policy: NetworkOnly) {
      photoVideoSettings { encodings { encoding allowed available hardware } maxEffort recommended }
    }
  `);
  const save = graphql(`
    mutation SetPhotoVideoPolicy($allowed: [PhotoVideoEncoding!]!, $maxEffort: PhotoVideoEffort!) {
      setPhotoVideoPolicy(allowed: $allowed, maxEffort: $maxEffort) { encodings { encoding allowed available hardware } maxEffort recommended }
    }
  `);
  $effect(() => { void fetchQuery(settings); });

  let current = $state(null);
  let allowed = $state([]);
  let maxEffort = $state("BALANCED");
  let saving = $state(false);
  $effect(() => {
    const data = $settings.data?.photoVideoSettings;
    if (data) reset(data);
  });
  function reset(data) {
    current = data;
    allowed = data.encodings.filter((e) => e.allowed).map((e) => e.encoding);
    maxEffort = data.maxEffort;
  }

  // Why a row can't run here.
  function unavailable(encoding) {
    if (encoding === "AV1_HARDWARE") return "This server’s graphics hardware can’t encode AV1, or none was found.";
    if (encoding === "H264_HARDWARE") return "No graphics hardware here encodes H.264 for Photos.";
    return "This server’s ffmpeg doesn’t have this encoder.";
  }
  const toggle = (encoding, on) => (allowed = on ? [...allowed, encoding] : allowed.filter((e) => e !== encoding));
  // What a library that hasn't chosen would get with these boxes ticked.
  let recommended = $derived(current?.encodings.find((e) => allowed.includes(e.encoding) && e.available)?.encoding ?? "ORIGINAL");
  let changed = $derived(!!current && (maxEffort !== current.maxEffort || current.encodings.some((e) => e.allowed !== allowed.includes(e.encoding))));

  async function submit() {
    saving = true;
    const result = await attempt(() => save.mutate({ allowed, maxEffort }), "Video settings saved");
    saving = false;
    if (result?.data) reset(result.data.setPhotoVideoPolicy);
  }
</script>

<section class="videos">
  <header>
    <span class="glyph"><FilmStrip size={20} /></span>
    <div>
      <h3>Videos</h3>
      <p>How the storage saver may re-encode people’s videos. Graphics hardware is quick and spares the processor; the processor makes smaller copies, slowly. People pick from what you allow in Account → Photos.</p>
    </div>
  </header>
  {#if !$settings.data && failure($settings)}
    <p class="error" role="alert">{failure($settings)}</p>
  {:else if current}
    <ul>
      {#each current.encodings as row (row.encoding)}
        {@const info = ENCODINGS[row.encoding]}
        <li class:off={!row.available}>
          <label class="toggle">
            <input type="checkbox" class="switch" checked={allowed.includes(row.encoding)} onchange={(e) => toggle(row.encoding, e.currentTarget.checked)} />
            <span>
              <span class="head"><strong>{info.title}</strong>{#if row.encoding === recommended}<Chip label="Default" size="compact" tone="success" />{/if}</span>
              <small>{row.available ? info.hint(row.hardware) : unavailable(row.encoding)}</small>
            </span>
          </label>
        </li>
      {/each}
    </ul>
    {#if !allowed.length}<p class="error" role="alert">Allow at least one, even if only keeping originals.</p>{/if}
    <div class="field">
      Most effort on the processor
      <Segmented bind:value={maxEffort} items={EFFORTS} label="Most effort on the processor" size="sm" />
      <small>{maxEffort === "THOROUGH" ? "People may choose the slowest, smallest copies: on a small server one long 4K video can keep the processor busy for hours." : maxEffort === "QUICK" ? "Copies made on the processor take the least time, at a little more space." : "People may choose Quick or Balanced; Balanced is the default."}</small>
    </div>
    <p class="note">People who haven’t chosen get the first allowed one this server runs{recommended === "ORIGINAL" ? ": here that’s keeping originals." : "."} A choice you stop allowing falls back to it. Copies already made stay.</p>
    <div class="actions">
      {#if changed}<button class="btn ghost sm" onclick={() => reset(current)}>Undo</button>{/if}
      <button class="btn primary sm" disabled={!changed || !allowed.length || saving} onclick={submit}>{#if saving}<span class="spinner sm"></span>{/if}Save</button>
    </div>
  {:else}
    <div class="skeleton block"></div>
  {/if}
</section>

<style>
  .videos { display: grid; gap: 14px; }
  header { display: flex; gap: 12px; align-items: flex-start; }
  .glyph { display: grid; place-items: center; flex: none; width: 38px; height: 38px; border-radius: 12px; background: var(--surface-2); color: var(--text-2); }
  h3 { font-size: 1rem; font-weight: 650; }
  header p { color: var(--text-2); font-size: 0.9rem; line-height: 1.5; margin-top: 4px; }
  ul { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  li { padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); min-width: 0; }
  li.off { opacity: 0.6; }
  .toggle { display: flex; align-items: center; gap: 12px; cursor: pointer; }
  .toggle > span { display: grid; gap: 2px; min-width: 0; }
  .head { display: flex; align-items: center; gap: 8px; }
  .head strong { font-size: 0.9rem; font-weight: 600; }
  .toggle small, .field small { color: var(--text-3); font-size: 0.8rem; line-height: 1.35; }
  .field { display: grid; gap: 6px; font-size: 0.88rem; font-weight: 550; color: var(--text-2); }
  .note { margin: 0; color: var(--text-3); font-size: 0.82rem; line-height: 1.45; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; }
  .error { color: var(--danger); font-size: 0.88rem; margin: 0; }
  .block { height: 280px; border-radius: var(--r); }
</style>
