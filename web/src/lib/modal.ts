// SPDX-License-Identifier: AGPL-3.0-only
//
// Keyboard focus for a full-screen view that isn't a bits-ui `Dialog` (the
// photo viewer, a memory, a public link's photo): focus moves into it when
// it opens, Tab and Shift+Tab stay inside it, and focus goes back to what
// had it when it closes.

const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type=hidden])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "video[controls]",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

function focusables(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((element) => element.getClientRects().length > 0 && !element.closest("[inert]"));
}

interface ModalOptions {
  /** What takes focus back on closing, before what had it on opening: the tile of the photo stepped to. */
  returnTo?: () => HTMLElement | null;
}

/**
 * `use:modal` on the view's root. It takes focus itself (with
 * `tabindex="-1"`), so a screen reader announces its label, and arrow keys
 * the page listens for keep working.
 */
export function modal(node: HTMLElement, options: ModalOptions = {}) {
  let returnTo = options.returnTo;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  if (!node.hasAttribute("tabindex")) node.tabIndex = -1;
  queueMicrotask(() => { if (!node.contains(document.activeElement)) node.focus({ preventScroll: true }); });

  function keydown(event: KeyboardEvent) {
    if (event.key !== "Tab" || event.defaultPrevented) return;
    const inside = focusables(node);
    if (!inside.length) {
      event.preventDefault();
      node.focus({ preventScroll: true });
      return;
    }
    const first = inside[0]!, last = inside[inside.length - 1]!;
    const at = document.activeElement;
    if (event.shiftKey && (at === first || at === node)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && at === last) {
      event.preventDefault();
      first.focus();
    }
  }
  // Focus that leaves by other means (a click on nothing, a closed menu
  // handing it to the body) comes back, unless a dialog over it took it.
  function focusin(event: FocusEvent) {
    const target = event.target as Node | null;
    if (!target || node.contains(target)) return;
    if (target instanceof Element && target.closest("[role=dialog], [role=alertdialog], [role=menu], [data-dialog-content]")) return;
    node.focus({ preventScroll: true });
  }
  node.addEventListener("keydown", keydown);
  document.addEventListener("focusin", focusin);
  return {
    update(next: ModalOptions = {}) {
      returnTo = next.returnTo;
    },
    destroy() {
      node.removeEventListener("keydown", keydown);
      document.removeEventListener("focusin", focusin);
      const back = returnTo?.() ?? (opener?.isConnected ? opener : null);
      // After the view has gone, so nothing in it steals focus back.
      queueMicrotask(() => back?.focus({ preventScroll: true }));
    },
  };
}
