<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import Button from "$components/Button.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { app, changeServer } from "$lib/session.svelte.js";
  import { listAccounts } from "$lib/tokens.js";

  let { width, disabled = false }: { width?: number; disabled?: boolean } = $props();
  let confirming = $state(false);

  $effect(() => {
    if (disabled) confirming = false;
  });

  function ask() {
    if (listAccounts().length) confirming = true;
    else changeServer();
  }
</script>

<Button {width} {disabled} height={76} icon="globe" label="Change server" onPress={ask} />
{#if confirming && !disabled}
  {@const count = listAccounts().length}
  <Sheet title={`Leave ${app.server?.name ?? "this server"}?`}
    choices={[
      { value: "stay", label: "Stay" },
      { value: "change", label: "Change server", hint: count > 1 ? `Signs all ${count} people out of this TV` : "Signs you out of this TV" },
    ]}
    onPick={(value) => { confirming = false; if (value === "change") changeServer(); }}
    onDismiss={() => { confirming = false; }} />
{/if}
