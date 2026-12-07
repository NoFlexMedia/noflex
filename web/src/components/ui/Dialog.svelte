<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  // Transition factories keyed off the node's variant class. expoOut is --ease-out.
  function variant_in(node) {
    if (node.classList.contains("bottom")) return fly(node, { y: 80, duration: motionMs(360), easing: expoOut, opacity: 0 });
    return node.classList.contains("sheet")
      ? fly(node, { x: sideSheet.travel, duration: motionMs(sideSheet.duration), easing: expoOut, opacity: 0 })
      : scale(node, { start: 0.96, duration: motionMs(280), easing: expoOut, opacity: 0 });
  }
  function variant_out(node) {
    if (node.classList.contains("bottom")) return fly(node, { y: 80, duration: motionMs(220), easing: expoOut, opacity: 0 });
    return node.classList.contains("sheet")
      ? fly(node, { x: sideSheet.travel, duration: motionMs(220), easing: expoOut, opacity: 0 })
      : scale(node, { start: 0.97, duration: motionMs(160), easing: expoOut, opacity: 0 });
  }
</script>

<script>
  import X from "phosphor-svelte/lib/X";
  import { Dialog } from "bits-ui";
  import { fade, fly, scale } from "svelte/transition";
  import { expoOut } from "svelte/easing";
  import { motionMs } from "$lib/ui.svelte.js";
  import { sideSheet } from "$motion";

  /**
   * `variant`: "center" (default), "sheet" (slides in from the right) or
   * "bottom" (an action sheet rising from the bottom edge, for phones).
   * `portal`: where to mount it, for a dialog over a fullscreen element.
   */
  let { open = $bindable(false), title, description = null, variant = "center", width = 520, onclose = null, portal = undefined, trigger = null, onOpenAutoFocus = undefined, children, footer = null } = $props();
  let triggerNode = $state(null);

  function change(next) {
    open = next;
    if (!next) onclose?.();
  }

  function restoreTrigger(event) {
    if (!triggerNode?.isConnected) return;
    event.preventDefault();
    triggerNode.focus({ preventScroll: true });
  }
</script>

<Dialog.Root {open} onOpenChange={change}>
  {#if trigger}
    <Dialog.Trigger bind:ref={triggerNode}>
      {#snippet child({ props })}{@render trigger(props)}{/snippet}
    </Dialog.Trigger>
  {/if}
  <Dialog.Portal to={portal}>
    <Dialog.Overlay forceMount>
      {#snippet child({ props, open })}
        {#if open}<div {...props} class="overlay" transition:fade={{ duration: motionMs(sideSheet.scrim) }}></div>{/if}
      {/snippet}
    </Dialog.Overlay>
    <Dialog.Content forceMount {onOpenAutoFocus} onCloseAutoFocus={trigger ? restoreTrigger : undefined}>
      {#snippet child({ props, open })}
        {#if open}
          <div {...props} class="dialog {variant}" style:--w="{width}px" in:variant_in out:variant_out>
            <header>
              <div>
                <Dialog.Title class="title">{title}</Dialog.Title>
                {#if description}<Dialog.Description class="description">{description}</Dialog.Description>{/if}
              </div>
              <Dialog.Close class="icon-btn sm" aria-label="Close"><X size={18} /></Dialog.Close>
            </header>
            <div class="body">{@render children?.()}</div>
            {#if footer}<footer>{@render footer()}</footer>{/if}
          </div>
        {/if}
      {/snippet}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>


<style>
  .overlay { position: fixed; inset: 0; z-index: 80; background: rgb(3 4 6 / 0.7); backdrop-filter: blur(8px); }
  .dialog {
    position: fixed;
    z-index: 81;
    display: flex;
    flex-direction: column;
    background: linear-gradient(180deg, rgb(255 255 255 / 0.03), transparent 120px), #111318;
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow-3);
    outline: none;
  }
  .center { left: 50%; top: 50%; translate: -50% -50%; width: min(var(--w), calc(100vw - 32px)); max-height: min(86dvh, 860px); border-radius: var(--r-xl); }
  .sheet { top: 10px; right: 10px; bottom: 10px; width: min(var(--w), calc(100vw - 20px)); border-radius: var(--r-xl); }
  .bottom { left: 50%; bottom: 0; translate: -50% 0; width: min(var(--w), 100vw); max-height: 86dvh; border-radius: var(--r-xl) var(--r-xl) 0 0; border-bottom: 0; padding-bottom: env(safe-area-inset-bottom); }
  .bottom::before { content: ""; position: absolute; top: 8px; left: 50%; width: 36px; height: 4px; margin-left: -18px; border-radius: 9px; background: var(--line-strong); }
  .bottom header { padding: 22px 16px 10px 20px; }
  .bottom header :global(.title) { font-size: 1.06rem; }
  .bottom header :global(.description) { margin-top: 2px; font-size: 0.84rem; color: var(--text-3); }
  .bottom .body { padding: 4px 8px 12px; }
  header { display: flex; align-items: flex-start; justify-content: space-between; gap: 16px; padding: 22px 22px 6px 26px; }
  header :global(.title) { font-size: 1.22rem; font-weight: 650; letter-spacing: -0.02em; }
  header :global(.description) { color: var(--text-2); font-size: 0.9rem; margin-top: 6px; }
  .body { padding: 14px 26px 24px; overflow-y: auto; overscroll-behavior: contain; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 16px 22px; border-top: 1px solid var(--line); }
</style>
