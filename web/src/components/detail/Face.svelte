<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** Exact words: a filmography, without the nearest neighbours a name also has. */
  export const searchFor = (name) => `/search?q=${encodeURIComponent(name)}&mode=LEXICAL`;
</script>

<script>
  import Artwork from "$components/Artwork.svelte";

  /** A credited person's photo in a circle, or their initials on a hue of their own. */
  let { person, size } = $props();

  const initials = (name) => name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part[0]).join("").toUpperCase();
  const hue = (name) => [...name].reduce((sum, char) => sum + char.charCodeAt(0), 0) % 360;
</script>

<span class="face" aria-hidden="true" style:width="{size}px" style:height="{size}px">
  <Artwork work={{ title: person.name, images: person.photo ? [person.photo] : [] }} kind="photo" width={size} rounded={false}>
    <span class="initials" style:--h={hue(person.name)} style:font-size="{size / 4}px">{initials(person.name)}</span>
  </Artwork>
</span>

<style>
  .face { display: block; flex: none; overflow: hidden; border-radius: 50%; box-shadow: 0 0 0 1px rgb(255 255 255 / 0.07); }
  .initials { display: grid; place-items: center; height: 100%; background: hsl(var(--h) 24% 18%); color: hsl(var(--h) 40% 82%); font-weight: 650; letter-spacing: -0.02em; }
</style>
