<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Tracks while they load, in a track row's own geometry (`TrackList`): the
     number, the cover where rows have one, the title and its line, the
     length. The shimmer is the shared `.skeleton`'s, stopped under reduced
     motion. -->
<script>
  let { count = 8, art = false } = $props();
</script>

<div class="skeletons" aria-hidden="true">
  {#each Array(count) as _, index}
    <div class="row" class:art>
      <span class="skeleton num"></span>
      {#if art}<span class="skeleton cover"></span>{/if}
      <span class="what"><span class="skeleton title" style:width="{46 + ((index * 37) % 30)}%"></span><span class="skeleton line" style:width="{24 + ((index * 23) % 18)}%"></span></span>
      <span class="skeleton time"></span>
    </div>
  {/each}
</div>

<style>
  .skeletons { display: grid; }
  .row { display: grid; grid-template-columns: 32px minmax(0, 1fr) auto; align-items: center; gap: 12px; min-height: 52px; padding: 6px 48px 6px 12px; }
  .row.art { grid-template-columns: 32px 44px minmax(0, 1fr) auto; }
  .num { justify-self: center; width: 14px; height: 12px; border-radius: 4px; }
  .cover { width: 44px; height: 44px; border-radius: var(--r-xs); }
  .what { display: grid; gap: 7px; }
  .title { height: 13px; border-radius: 5px; }
  .line { height: 10px; border-radius: 5px; opacity: 0.7; }
  .time { width: 34px; height: 11px; border-radius: 5px; }
</style>
