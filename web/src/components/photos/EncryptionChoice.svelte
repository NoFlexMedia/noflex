<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  /**
   * Whether a Photos library's files are encrypted on disk, and what each
   * way costs. `required` is the administrator insisting on it.
   */
  let { checked = $bindable(true), required = false } = $props();
</script>

<div class="choice">
  <label class="toggle">
    <input type="checkbox" class="switch" bind:checked disabled={required} />
    <span><strong>Encrypt photos on disk</strong><small>{required ? "Your administrator requires it on this server." : checked ? "On: someone who takes the server’s disk or browses its folders sees only scrambled files." : "Off: your photos are ordinary files on the server."}</small></span>
  </label>
  <ul class="tradeoff">
    <li><strong>Encrypted</strong> photos open only with the server’s key file, <code>photos.key</code>. If it’s lost, so are they, backups of the photos included, so the server’s administrator must keep a copy of it somewhere safe.</li>
    <li><strong>Unencrypted</strong> photos can be backed up and opened by any tool, with nothing to lose. The server’s own disk encryption, if it has it, still keeps them from a stolen disk.</li>
  </ul>
</div>

<style>
  .choice { display: grid; gap: 10px; }
  .toggle { display: flex; align-items: center; gap: 12px; cursor: pointer; }
  .toggle span { display: grid; }
  .toggle strong { font-size: 0.9rem; font-weight: 600; }
  .toggle small { color: var(--text-3); font-size: 0.8rem; }
  .tradeoff { display: grid; gap: 6px; margin: 0; padding: 10px 12px; list-style: none; border-radius: var(--r-s); background: var(--surface-2); color: var(--text-2); font-size: 0.8rem; line-height: 1.5; }
  .tradeoff strong { color: var(--text); font-weight: 600; }
  .tradeoff code { font-size: 0.78rem; }
</style>
