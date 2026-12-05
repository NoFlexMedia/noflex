// SPDX-License-Identifier: AGPL-3.0-only
//
// A row of keys stacked in a Column. Up and Down land on the key under the one that
// had focus, where a Row returns to whichever key it last held. By position, not
// index, as a keyboard's bottom row has wide keys.

import { activeElement, getElementScreenRect, type ElementNode, type NodeProps } from "@solidtv/solid";
import { handleNavigation, navigableForwardFocus, spatialForwardFocus } from "@solidtv/solid/primitives";
import { untrack } from "solid-js";

const onLeft = handleNavigation("left");
const onRight = handleNavigation("right");

// The key spanning the focused one's centre, and the nearest key when none does, as
// from a field beside the keyboard. Nearest alone would tie between a key's two
// neighbours below when they're a single and a wide one.
function underFocus(this: ElementNode): boolean | void {
  const from = untrack(activeElement);
  if (from) {
    const { x, width } = getElementScreenRect(from);
    const centre = x + width / 2;
    const index = this.children.findIndex((key) => {
      const rect = getElementScreenRect(key);
      return !key.skipFocus && rect.x <= centre && centre <= rect.x + rect.width;
    });
    if (index !== -1) {
      this.selected = index;
      return navigableForwardFocus.call(this, this);
    }
  }
  return spatialForwardFocus.call(this, this);
}

// A Row sets its own forwardFocus over whatever it's given, hence a view.
export default function KeyRow(props: NodeProps) {
  return <view {...props} display="flex" selected={0} onLeft={onLeft} onRight={onRight} forwardFocus={underFocus} />;
}
