<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Dialog from "$components/ui/Dialog.svelte";

  const id = $props.id();
  let open = $state(false);
  let address = $state("");
  let error = $state("");
  let field = $state(null);

  function serverOrigin(input) {
    const value = input.trim();
    const scheme = /^https?:\/\//i.exec(value)?.[0];
    // Check the authority before URL can normalize away a path or empty credentials.
    const authority = /^(\[[0-9a-f:.]+\]|[^/\\\s:@?#%]+)(?::(\d+))?\/?$/i.exec(value.slice(scheme?.length ?? 0));
    if (!authority) return null;
    const [, host, port] = authority;
    // A bare single-label host with a port looks like an opaque URL.
    if (!scheme && port && !host.includes(".") && !host.startsWith("[") && host.toLowerCase() !== "localhost") return null;
    try {
      const url = new URL(`${scheme ?? "http://"}${host}${port ? `:${port}` : scheme ? "" : ":28793"}`);
      if (!host.startsWith("[")) {
        const hostname = url.hostname.replace(/\.$/, "");
        if (!hostname.split(".").every((label) => /^[a-z\d](?:[a-z\d-]{0,61}[a-z\d])?$/i.test(label))) return null;
        // Don't turn a bare number or a shortened IP into an unexpected address.
        if (/^\d+(?:\.\d+){3}$/.test(hostname) && hostname !== host) return null;
      }
      return url.origin;
    } catch {
      return null;
    }
  }

  function focusAddress(event) {
    address = "";
    error = "";
    if (!field) return;
    event.preventDefault();
    field.focus({ preventScroll: true });
  }

  function submit(event) {
    event.preventDefault();
    const origin = serverOrigin(address);
    if (!origin) {
      error = "Use an HTTP or HTTPS server address without a path, query, fragment or sign-in details.";
      field?.focus();
      return;
    }
    location.assign(origin);
  }
</script>

<Dialog bind:open title="Change server" description="Open a different NoFlex server in this tab." width={440} onOpenAutoFocus={focusAddress}>
  {#snippet trigger(props)}
    <button {...props} class="btn ghost sm" type="button">Change server</button>
  {/snippet}
  <form {id} class="stack" onsubmit={submit}>
    <label class="field">Server address
      <input bind:this={field} bind:value={address} oninput={() => (error = "")} inputmode="url" placeholder="http://192.168.1.20:28793" autocomplete="off" autocapitalize="off" spellcheck="false" aria-invalid={!!error} aria-describedby={error ? `${id}-error` : undefined} />
    </label>
    {#if error}<p id={`${id}-error`} class="error" role="alert">{error}</p>{/if}
  </form>
  {#snippet footer()}
    <button class="btn ghost" type="button" onclick={() => (open = false)}>Cancel</button>
    <button class="btn primary" type="submit" form={id}>Open server</button>
  {/snippet}
</Dialog>

<style>
  .error { color: var(--danger); font-size: 0.88rem; }
</style>
