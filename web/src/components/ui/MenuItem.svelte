<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { DropdownMenu } from "bits-ui";

  /** `hint` is a key that does the same; `detail` a line under the label saying more. */
  let { icon: Glyph = null, danger = false, disabled = false, href = null, onSelect = () => {}, hint = null, detail = null, children } = $props();
</script>

{#if href}
  <DropdownMenu.Item class="nf-menu-item" {disabled}>
    {#snippet child({ props })}
      <a {...props} {href} class:danger>{#if Glyph}<Glyph size={17} />{/if}<span>{@render children()}{#if detail}<small class="detail">{detail}</small>{/if}</span>{#if hint}<kbd>{hint}</kbd>{/if}</a>
    {/snippet}
  </DropdownMenu.Item>
{:else}
  <DropdownMenu.Item class="nf-menu-item {danger ? 'danger' : ''}" {disabled} {onSelect}>
    {#if Glyph}<Glyph size={17} />{/if}<span>{@render children()}{#if detail}<small class="detail">{detail}</small>{/if}</span>{#if hint}<kbd>{hint}</kbd>{/if}
  </DropdownMenu.Item>
{/if}
