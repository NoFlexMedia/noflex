<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Credit for quoted text (DESIGN.md Music, Quoted text is credited where it
     shows): one quiet line under a biography, a description or lyrics found
     online. "From Wikipedia · CC BY-SA 4.0", the source's name linking its page
     and the license its terms; lyrics read "Lyrics from LRCLIB". -->
<script>
  /** @type {{ source: { name: string, url?: string | null, license?: string | null, licenseUrl?: string | null } | null | undefined, lead?: string, class?: string }} */
  let { source, lead = "From", class: place = "" } = $props();
</script>

{#if source?.name}
  <p class="source-credit {place}">
    {lead}
    {#if source.url}<a href={source.url} target="_blank" rel="noopener noreferrer">{source.name}</a>{:else}{source.name}{/if}
    {#if source.license}
      ·
      {#if source.licenseUrl}<a href={source.licenseUrl} target="_blank" rel="noopener noreferrer license">{source.license}</a>{:else}{source.license}{/if}
    {/if}
  </p>
{/if}

<style>
  .source-credit { color: var(--text-3); font-size: 0.78rem; line-height: 1.4; }
  a { color: inherit; text-decoration: underline; text-underline-offset: 2px; text-decoration-color: color-mix(in srgb, currentColor 40%, transparent); }
  a:hover { color: var(--text-2); }
  a:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; border-radius: 2px; }
</style>
