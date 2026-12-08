<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { activeElement, getElementScreenRect, handleNavigation, navigableForwardFocus,
    spatialForwardFocus, View, type ElementNode, type ViewProps } from "svelte-tv-native";

  let { ref = $bindable(), ...props }: ViewProps = $props();
  const onLeft = handleNavigation("left");
  const onRight = handleNavigation("right");

  // Wide keys own the space they span; row memory would make Up and Down wander.
  function underFocus(this: ElementNode, row: ElementNode) {
    const from = activeElement();
    if (from) {
      const { x, width } = getElementScreenRect(from);
      const centre = x + width / 2;
      const index = row.children.findIndex((child) => {
        const rect = getElementScreenRect(child);
        return !child.skipFocus && rect.x <= centre && centre <= rect.x + rect.width;
      });
      if (index !== -1) {
        row.selected = index;
        return navigableForwardFocus.call(row, row);
      }
    }
    return spatialForwardFocus.call(row, row);
  }
</script>

<View {...props} bind:ref display="flex" selected={0} {onLeft} {onRight} forwardFocus={underFocus} />
