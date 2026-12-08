<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import X from "phosphor-svelte/lib/X";

  /**
   * The one chip (DESIGN.md, Chips and badges): a status, a fact or a filter.
   * Its width is its content's, with the same padding on both sides, and it
   * never wraps: a label too long for its row ends in an ellipsis, and
   * `fullLabel` (or `label`) stays its accessible name and its tooltip.
   *
   * It renders a link with `href`, a button with `onclick` (a filter: pass
   * `selected` for one that toggles) or `onremove` (a removable filter, ending
   * in ✕), and a plain span otherwise. `class` is for placing it, never for
   * styling it. A `title` is its tooltip while the label isn't cut short.
   * Given a `role` (a `radio` in a radiogroup), it states its own selection
   * (`aria-checked`) instead of `aria-pressed`. `leading` draws in the icon's
   * place: give it the `icon` class to size and tint it as one (a spinner is
   * `<span class="spinner icon">`).
   *
   * @type {{
   *   label: string,
   *   fullLabel?: string,
   *   detail?: string,
   *   size?: "compact" | "regular",
   *   tone?: "neutral" | "progress" | "success" | "warning" | "danger",
   *   look?: "fill" | "outline",
   *   shape?: "pill" | "square",
   *   solid?: boolean,
   *   mono?: boolean,
   *   icon?: import("svelte").Component<any>,
   *   leading?: import("svelte").Snippet,
   *   progress?: number | null,
   *   href?: string,
   *   onclick?: (event: MouseEvent) => void,
   *   onremove?: () => void,
   *   selected?: boolean,
   *   disabled?: boolean,
   *   role?: string,
   *   title?: string,
   *   class?: string,
   *   [key: string]: any,
   * }}
   */
  let {
    label,
    fullLabel = undefined,
    detail = undefined,
    size = "compact",
    tone = "neutral",
    look = "fill",
    shape = "pill",
    solid = false,
    mono = false,
    icon: Icon = undefined,
    leading = undefined,
    progress = null,
    href = undefined,
    onclick = undefined,
    onremove = undefined,
    selected = undefined,
    disabled = false,
    role = undefined,
    title: tip = undefined,
    class: className = "",
    ...rest
  } = $props();

  let interactive = $derived(!!(href || onclick || onremove));
  let name = $derived(fullLabel ?? label);
  let shortened = $derived(name !== label);
  /** Set only while the label is cut short, so a chip that fits carries no tooltip. */
  let title = $state(/** @type {string | undefined} */ (undefined));

  /** @param {MouseEvent} event */
  function hover(event) {
    const text = /** @type {HTMLElement} */ (event.currentTarget).querySelector(".label");
    title = shortened || (text && text.scrollWidth > text.clientWidth) ? name : undefined;
  }

  let element = $derived(href ? "a" : interactive ? "button" : "span");
</script>

<svelte:element
  this={element}
  {...rest}
  class="nf-chip {size} {tone} {look} {shape} {className}"
  class:solid
  class:mono
  class:interactive
  class:selected
  href={href}
  type={element === "button" ? "button" : undefined}
  onclick={onremove ?? onclick}
  aria-pressed={element === "button" && !onremove && !role && selected !== undefined ? selected : undefined}
  aria-label={onremove ? `Remove ${name}` : undefined}
  disabled={element === "button" ? disabled : undefined}
  role={role}
  title={title ?? tip}
  onmouseenter={hover}
>
  {#if leading}{@render leading()}{:else if Icon}<Icon class="icon" aria-hidden="true" />{/if}
  {#if shortened}
    <span class="label" aria-hidden="true">{label}</span><span class="sr-only">{name}</span>
  {:else}
    <span class="label">{label}</span>
  {/if}
  {#if detail}<span class="detail">{detail}</span>{/if}
  {#if onremove}<X class="icon" weight="bold" aria-hidden="true" />{/if}
  {#if progress != null}<span class="meter" aria-hidden="true"><span style:width="{Math.min(1, Math.max(0, progress)) * 100}%"></span></span>{/if}
</svelte:element>

<style>
  .nf-chip {
    position: relative;
    display: inline-flex;
    align-items: center;
    /* Its content's width even where a flex column or grid would stretch it, and free to shrink to an ellipsis in a row. */
    width: fit-content;
    flex: 0 1 auto;
    max-width: 100%;
    min-width: 0;
    box-sizing: border-box;
    border: 1px solid transparent;
    border-radius: 999px;
    background: var(--fill);
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    font-variant-numeric: tabular-nums;
    text-decoration: none;
    vertical-align: middle;
    --fill: var(--surface-2);
    --ink: var(--text-2);
    --mark: var(--ink);
  }
  .compact { font: var(--chip-compact-font); padding: var(--chip-compact-pad); gap: var(--chip-compact-gap); --icon: var(--chip-compact-icon); }
  .regular { font: var(--chip-regular-font); padding: var(--chip-regular-pad); gap: var(--chip-regular-gap); --icon: var(--chip-regular-icon); }
  .label { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .detail { color: var(--text-3); font-weight: 500; }
  .nf-chip :global(.icon) { width: var(--icon); height: var(--icon); flex: none; color: var(--mark); }

  .progress { --fill: var(--accent-soft); --ink: var(--accent); }
  .success { --fill: var(--success-soft); --ink: var(--success); }
  .warning { --fill: var(--warning-soft); --ink: var(--warning); }
  .danger { --fill: var(--danger-soft); --ink: var(--danger); }
  .outline { --fill: transparent; border-color: var(--line-strong); }
  .outline.neutral { --ink: var(--text-2); }
  .square { border-radius: var(--r-xs); font-weight: 700; letter-spacing: 0.04em; }
  .mono { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-weight: 500; }
  /* Over artwork: the scrim carries the label, the icon keeps the tone. */
  .solid { --mark: var(--ink); --fill: rgb(7 8 11 / 0.78); color: var(--text); backdrop-filter: blur(10px); }

  .interactive { cursor: pointer; transition: border-color var(--t-fast), color var(--t-fast), background var(--t-fast), transform var(--t-release) var(--ease-spring); }
  /* At rest a filter is outlined; selected, it takes the accent instead. */
  .interactive:is(.outline, .fill.neutral):not(.selected) { --fill: transparent; border-color: var(--line); }
  .interactive:hover { border-color: var(--line-strong); color: var(--text); }
  .interactive:active:not(:disabled) { transform: scale(var(--press-small)); transition-duration: var(--t-press); }
  .interactive:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; border-radius: 999px; }
  .interactive.square:focus-visible { border-radius: var(--r-xs); }
  .selected { --fill: var(--accent-soft); border-color: rgb(212 255 90 / 0.4); color: var(--text); --mark: var(--accent); }
  .selected:hover { border-color: rgb(212 255 90 / 0.6); }
  .nf-chip:disabled { opacity: 0.45; cursor: default; }

  .meter { position: absolute; left: 0; right: 0; bottom: 0; height: 2px; background: rgb(255 255 255 / 0.12); }
  .meter span { display: block; height: 100%; background: var(--accent); transition: width var(--t-slow) var(--ease-out); }
</style>
