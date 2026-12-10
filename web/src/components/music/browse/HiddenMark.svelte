<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- A hidden track's mark (DESIGN.md Music, Don't play this): an eye-slash before
     its length in the shared track row and the queue's row, named for assistive
     tech and as a tooltip. The row dims itself with `.hidden-track`. -->
<script>
  import EyeSlash from "phosphor-svelte/lib/EyeSlash";
</script>

<span class="hidden-mark" role="img" aria-label="Hidden from autoplay" title="Hidden from autoplay"><EyeSlash size={14} /></span>

<style>
  .hidden-mark { display: inline-grid; place-items: center; color: var(--text-3); vertical-align: -2px; }
</style>
