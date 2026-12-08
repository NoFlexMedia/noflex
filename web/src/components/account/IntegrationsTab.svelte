<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowSquareOut from "phosphor-svelte/lib/ArrowSquareOut";
  import Check from "phosphor-svelte/lib/Check";
  import Copy from "phosphor-svelte/lib/Copy";
  import Link from "phosphor-svelte/lib/Link";
  import Plug from "phosphor-svelte/lib/Plug";
  import Plus from "phosphor-svelte/lib/Plus";
  import User from "phosphor-svelte/lib/User";
  import WebhooksLogo from "phosphor-svelte/lib/WebhooksLogo";
  import { graphql } from "$houdini";
  import { newExternalNonce, webUrl } from "$lib/api.js";
  import { date } from "$lib/format.js";
  import { refetch } from "$lib/graphql.js";
  import { ApiError } from "$refresh";
  import { attempt, confirmAction, poll, toast } from "$lib/ui.svelte.js";

  let { account } = $props();
  const startIdentityLink = graphql(`
    mutation StartIdentityLink($provider: String!, $nonce: String!) {
      startExternalIdentityLink(provider: $provider, clientNonce: $nonce) { authorizationUrl }
    }
  `);
  const revokeIdentityMutation = graphql(`
    mutation RevokeExternalIdentity($provider: String!) { revokeExternalIdentity(provider: $provider) { ...MyExternalIdentities_remove } }
  `);
  const startPluginLink = graphql(`
    mutation StartPluginLink($plugin: String!) { startPluginLink(pluginId: $plugin) { authUrl state userCode } }
  `);
  const unlinkPlugin = graphql(`
    mutation UnlinkPluginAccount($plugin: String!) { unlinkPluginAccount(pluginId: $plugin) { ...MyPluginLinks_remove } }
  `);
  const createWebhookUrl = graphql(`
    mutation CreatePluginWebhookUrl($plugin: String!, $route: String!) {
      createPluginWebhookUrl(pluginId: $plugin, routeKey: $route) { url webhook { id createdAt } }
    }
  `);
  const revokeWebhookUrl = graphql(`
    mutation RevokePluginWebhookUrl($plugin: String!, $route: String!) {
      revokePluginWebhookUrl(pluginId: $plugin, routeKey: $route) { id createdAt }
    }
  `);

  let data = $derived($account.data);
  let identities = $derived(data?.myExternalIdentities ?? []);
  let providers = $derived(data?.externalAuthProviders ?? []);
  let unlinked = $derived(providers.filter((provider) => !identities.some((identity) => identity.pluginId === provider.id)));
  // An account made by signing in through a provider has no password.
  let hasPassword = $derived(data?.accountDeletion.passwordRequired ?? true);
  let links = $derived(data?.myPluginLinks ?? []);
  let linkable = $derived(data?.linkablePlugins ?? []);
  // A link stays listed after its plugin stops being linkable, so it can still be undone.
  let pluginRows = $derived([
    ...linkable.map((plugin) => ({ id: plugin.id, name: plugin.displayName, link: links.find((link) => link.pluginId === plugin.id) })),
    ...links.filter((link) => !linkable.some((plugin) => plugin.id === link.pluginId)).map((link) => ({ id: link.pluginId, name: link.pluginId, link })),
  ]);
  let webhooks = $derived(data?.myPluginWebhooks ?? []);
  let busy = $state("");
  /** A device-flow link waiting on the user: where to go and the code to type there. */
  let pending = $state(null);
  /** A webhook URL just made. The server keeps only its hash, so it shows until dismissed and never again. */
  let fresh = $state(null);

  // The plugin finishes a device flow on its own, so watch for the link to land.
  $effect(() => { if (pending) return poll(() => refetch(account), 3000); });
  $effect(() => {
    if (pending && links.some((link) => link.pluginId === pending.id)) {
      toast(`${pending.name} connected`, "success");
      pending = null;
    }
  });

  const providerName = (id) => providers.find((provider) => provider.id === id)?.displayName ?? id;

  async function linkIdentity(provider) {
    busy = provider.id;
    const result = (await attempt(() => startIdentityLink.mutate({ provider: provider.id, nonce: newExternalNonce() })))?.data;
    const url = webUrl(result?.startExternalIdentityLink.authorizationUrl);
    if (url) { location.assign(url); return; }
    if (result) toast("The provider returned an unusable sign-in link", "error");
    busy = "";
  }

  const onlySignIn = (name) => unlinked.length
    ? `${name} is the only way you can sign in. Link another provider before disconnecting it.`
    : `${name} is the only way you can sign in, so it can’t be disconnected.`;

  async function revokeIdentity(identity) {
    const name = providerName(identity.pluginId);
    const others = identities.filter((other) => other.pluginId !== identity.pluginId).map((other) => providerName(other.pluginId));
    if (!hasPassword && !others.length) { toast(onlySignIn(name), "error"); return; }
    const still = hasPassword ? "Your password still works." : `You can still sign in with ${others.join(" or ")}.`;
    if (!(await confirmAction({ title: `Disconnect ${name}?`, message: `You won’t be able to sign in with it until you link it again. ${still}`, confirmLabel: "Disconnect", danger: true }))) return;
    try {
      await revokeIdentityMutation.mutate({ provider: identity.pluginId });
      toast(`${name} disconnected`, "success");
    } catch (cause) {
      // Another identity went meanwhile, from another tab or device.
      if (cause instanceof ApiError && cause.codes.includes("LAST_SIGN_IN_METHOD")) {
        toast(onlySignIn(name), "error");
        refetch(account);
      } else {
        toast(cause instanceof Error ? cause.message : String(cause), "error");
      }
    }
  }

  async function connect(row) {
    busy = row.id;
    const result = await attempt(() => startPluginLink.mutate({ plugin: row.id }));
    busy = "";
    if (!result) return;
    const { authUrl, userCode } = result.data.startPluginLink;
    const url = webUrl(authUrl);
    if (!url) { toast(`${row.name} returned an unusable link`, "error"); return; }
    if (userCode) {
      pending = { id: row.id, name: row.name, url, code: userCode };
      window.open(url, "_blank", "noopener,noreferrer");
      return;
    }
    window.open(url, "_blank", "noopener,noreferrer");
    toast(`Finish connecting ${row.name} in the new tab`, "info", { label: "I’m done", run: () => refetch(account) });
  }

  function copyCode() {
    navigator.clipboard?.writeText(pending.code).then(() => toast("Code copied", "success"), () => toast("Couldn’t access the clipboard", "error"));
  }

  async function cancelLink() {
    const { id } = pending;
    pending = null;
    // Unlinking stops the plugin waiting for the code.
    await attempt(() => unlinkPlugin.mutate({ plugin: id }));
  }

  const hookName = (hook) => hook.label ?? hook.routeKey;

  async function makeWebhookUrl(hook) {
    if (hook.createdAt && !(await confirmAction({ title: `Replace the URL for ${hookName(hook)}?`, message: "The current URL stops working at once, so update the service that sends to it.", confirmLabel: "Replace", danger: true }))) return;
    busy = hook.id;
    const result = await attempt(() => createWebhookUrl.mutate({ plugin: hook.pluginId, route: hook.routeKey }));
    busy = "";
    if (!result) return;
    // A server without a public URL answers a path on itself.
    fresh = { id: hook.id, url: new URL(result.data.createPluginWebhookUrl.url, location.origin).href };
  }

  async function revokeWebhookUrlFor(hook) {
    if (!(await confirmAction({ title: `Revoke the URL for ${hookName(hook)}?`, message: "Anything still sending to it reaches nothing. You can make a new one later.", confirmLabel: "Revoke", danger: true }))) return;
    if (fresh?.id === hook.id) fresh = null;
    await attempt(() => revokeWebhookUrl.mutate({ plugin: hook.pluginId, route: hook.routeKey }), "URL revoked");
  }

  function copyWebhookUrl() {
    navigator.clipboard?.writeText(fresh.url).then(() => toast("URL copied", "success"), () => toast("Couldn’t access the clipboard", "error"));
  }

  async function unlink(row) {
    if (!(await confirmAction({ title: `Unlink ${row.name}?`, message: "NoFlex forgets the credentials it stored for this service.", confirmLabel: "Unlink", danger: true }))) return;
    await attempt(() => unlinkPlugin.mutate({ plugin: row.id }), `${row.name} unlinked`);
  }
</script>

{#if ($account.fetching && !$account.data)}
  <div class="grid" aria-busy="true">
    {#each [0, 1] as _}<div class="panel"><div class="skeleton head"></div><div class="skeleton line"></div><div class="skeleton line short"></div></div>{/each}
  </div>
{:else if data}
  <div class="grid stagger">
    <section class="panel" style:--i={0}>
      <header class="panel-head">
        <span class="panel-icon"><User size={19} /></span>
        <div><h2>Sign-in identities</h2><p>External accounts you can sign in with</p></div>
      </header>
      {#if identities.length}
        <ul class="list">
          {#each identities as identity (`${identity.pluginId}\0${identity.subject}`)}
            <li>
              <span class="mark on"><Check size={16} weight="bold" /></span>
              <span class="what"><strong>{identity.displayName || identity.username || providerName(identity.pluginId)}</strong><small>{providerName(identity.pluginId)} · {identity.email || identity.issuer} · linked {date(identity.linkedAt)}</small></span>
              <button class="btn ghost sm" onclick={() => revokeIdentity(identity)}>Disconnect</button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if unlinked.length}
        <div class="providers" class:spaced={identities.length}>
          {#each unlinked as provider (provider.id)}
            <button class="btn outline sm" onclick={() => linkIdentity(provider)} disabled={!!busy}>{#if busy === provider.id}<span class="spinner sm"></span>{:else}<Link size={15} />{/if}Link {provider.displayName}</button>
          {/each}
        </div>
      {:else if !identities.length}
        <p class="empty-note">This server has no external sign-in providers. An administrator can add one with an auth plugin.</p>
      {/if}
    </section>

    <section class="panel" style:--i={1}>
      <header class="panel-head">
        <span class="panel-icon"><Plug size={19} /></span>
        <div><h2>Connected services</h2><p>Scrobblers and other plugin accounts</p></div>
      </header>
      {#if pluginRows.length}
        <ul class="list">
          {#each pluginRows as row (row.id)}
            <li>
              <span class="mark" class:on={row.link}>{#if row.link}<Check size={16} />{:else}<Plug size={16} />{/if}</span>
              <span class="what"><strong>{row.name}</strong><small>{row.link ? `Connected${row.link.keys.length ? ` · ${row.link.keys.join(", ")}` : ""} · ${date(row.link.updatedAt)}` : pending?.id === row.id ? "Waiting for you to enter the code" : "Not connected"}</small></span>
              {#if row.link}
                <button class="btn ghost sm" onclick={() => unlink(row)}>Unlink</button>
              {:else if pending?.id !== row.id}
                <button class="btn sm" onclick={() => connect(row)} disabled={!!busy || !!pending}>{#if busy === row.id}<span class="spinner sm"></span>{:else}<ArrowSquareOut size={14} />{/if}Connect</button>
              {/if}
            </li>
            {#if pending?.id === row.id && !row.link}
              <li class="code-card fade-up" aria-live="polite">
                <span class="eyebrow">Enter this code at {new URL(pending.url).host}</span>
                <strong class="link-code mono">{pending.code}</strong>
                <small><span class="spinner sm"></span>Waiting for {row.name}</small>
                <div class="row">
                  <button class="btn sm" onclick={copyCode}><Copy size={14} />Copy code</button>
                  <a class="btn outline sm" href={pending.url} target="_blank" rel="noopener noreferrer"><ArrowSquareOut size={14} />Open {new URL(pending.url).host}</a>
                  <button class="btn ghost sm" onclick={cancelLink}>Cancel</button>
                </div>
              </li>
            {/if}
          {/each}
        </ul>
      {:else}
        <p class="empty-note">Nothing to connect yet. An administrator can add services to connect with plugins.</p>
      {/if}
    </section>

    {#if webhooks.length}
      <section class="panel" style:--i={2}>
        <header class="panel-head">
          <span class="panel-icon"><WebhooksLogo size={19} /></span>
          <div><h2>Webhooks</h2><p>Your own URLs for services that send NoFlex events for you</p></div>
        </header>
        <ul class="list">
          {#each webhooks as hook (hook.id)}
            <li>
              <span class="mark" class:on={hook.createdAt}>{#if hook.createdAt}<Check size={16} />{:else}<WebhooksLogo size={16} />{/if}</span>
              <span class="what"><strong>{hookName(hook)}</strong><small>{hook.pluginName} · {hook.createdAt ? `URL made ${date(hook.createdAt)}` : "No URL yet"}</small></span>
              {#if hook.createdAt}
                <button class="btn ghost sm" onclick={() => makeWebhookUrl(hook)} disabled={!!busy}>{#if busy === hook.id}<span class="spinner sm"></span>{/if}New URL</button>
                <button class="btn ghost sm" onclick={() => revokeWebhookUrlFor(hook)}>Revoke</button>
              {:else}
                <button class="btn sm" onclick={() => makeWebhookUrl(hook)} disabled={!!busy}>{#if busy === hook.id}<span class="spinner sm"></span>{:else}<Plus size={14} />{/if}Create URL</button>
              {/if}
            </li>
            {#if fresh?.id === hook.id}
              <li class="code-card fade-up" aria-live="polite">
                <span class="eyebrow">Copy it now: NoFlex won’t show it again</span>
                <code class="hook-url mono">{fresh.url}</code>
                {#if hook.path.includes("{")}<small>Replace each {"{…}"} part with what {hook.pluginName} expects.</small>{/if}
                <div class="row">
                  <button class="btn sm" onclick={copyWebhookUrl}><Copy size={14} />Copy URL</button>
                  <button class="btn ghost sm" onclick={() => (fresh = null)}>Done</button>
                </div>
              </li>
            {/if}
          {/each}
        </ul>
      </section>
    {/if}
  </div>
{/if}

<style>
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 380px), 1fr)); gap: 18px; }
  .skeleton.head { height: 38px; width: 60%; margin-bottom: 22px; border-radius: 11px; }
  .skeleton.line { height: 44px; margin-top: 12px; border-radius: 10px; }
  .skeleton.short { width: 65%; }
  .mark { display: grid; place-items: center; width: 34px; height: 34px; border-radius: 10px; background: var(--surface-2); color: var(--text-3); flex: none; }
  .mark.on { background: rgb(110 231 168 / 0.12); color: var(--success); }
  .what { flex: 1; display: grid; gap: 1px; min-width: 0; }
  .what small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .providers { display: flex; flex-wrap: wrap; gap: 8px; }
  .providers.spaced { margin-top: 14px; padding-top: 14px; border-top: 1px solid var(--line); }
  .code-card { display: grid; justify-items: center; gap: 8px; padding: 18px; border-radius: var(--r); background: var(--surface); border: 1px dashed var(--line-strong); text-align: center; }
  .code-card small { display: inline-flex; align-items: center; gap: 8px; color: var(--text-3); font-size: 0.84rem; }
  .code-card .row { display: flex; flex-wrap: wrap; justify-content: center; gap: 8px; margin-top: 4px; }
  .hook-url { max-width: 100%; color: var(--text); font-size: 0.86rem; overflow-wrap: anywhere; user-select: all; }
  .link-code { font-size: 1.9rem; font-weight: 700; letter-spacing: 0.22em; padding-left: 0.22em; color: var(--text); overflow-wrap: anywhere; }
</style>
