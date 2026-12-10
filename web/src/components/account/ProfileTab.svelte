<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Books from "phosphor-svelte/lib/Books";
  import Camera from "phosphor-svelte/lib/Camera";
  import CaretRight from "phosphor-svelte/lib/CaretRight";
  import Gear from "phosphor-svelte/lib/Gear";
  import Lock from "phosphor-svelte/lib/Lock";
  import Numpad from "phosphor-svelte/lib/Numpad";
  import PencilSimple from "phosphor-svelte/lib/PencilSimple";
  import ShieldCheck from "phosphor-svelte/lib/ShieldCheck";
  import Trash from "phosphor-svelte/lib/Trash";
  import UserCircle from "phosphor-svelte/lib/UserCircle";
  import { graphql, ParentalTagsStore } from "$houdini";
  import { date, splitList } from "$lib/format.js";
  import { fetchQuery, refetch } from "$lib/graphql.js";
  import { app, SHOW_LIBRARIES_KEY } from "$lib/session.svelte.js";
  import { attempt, confirmAction } from "$lib/ui.svelte.js";
  import { pictureForUpload } from "$lib/picture.js";
  import Avatar from "$components/Avatar.svelte";
  import Dialog from "$components/ui/Dialog.svelte";
  import DeleteAccount from "./DeleteAccount.svelte";
  import Select from "$components/ui/Select.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import { DEFAULT_SKIP } from "$segments";
  import { SPEED_STEPPER, speedLabel } from "$listening";
  import StepSelector from "$components/StepSelector.svelte";

  let { account } = $props();

  const QUALITIES = [
    { value: "AUTO", label: "Automatic", hint: "Best for the connection" },
    { value: "ORIGINAL", label: "Original", hint: "Full quality until you pick another" },
    { value: "UP_TO_2160P", label: "Up to 4K" },
    { value: "UP_TO_1080P", label: "Up to 1080p" },
    { value: "UP_TO_720P", label: "Up to 720p" },
    { value: "UP_TO_480P", label: "Up to 480p", hint: "Data saver" },
  ];

  const ratings = new ParentalTagsStore();
  $effect(() => { fetchQuery(ratings); });
  const changePasswordMutation = graphql(`
    mutation ChangePassword($current: String!, $next: String!) { changePassword(currentPassword: $current, newPassword: $next) }
  `);
  const setPreference = graphql(`
    mutation SetPreference($key: String!, $value: JSON!) {
      setPreference(key: $key, value: $value) { userId key value updatedAt ...Preferences_upsert }
    }
  `);
  const deletePreference = graphql(`
    mutation DeletePreference($key: String!) { deletePreference(key: $key) { ...Preferences_remove } }
  `);
  let data = $derived($account.data);
  let limits = $derived(data?.myRestrictions);
  let preferences = $derived(data?.preferences ?? []);
  let ratingNames = $derived.by(() => {
    const names = new Map(($ratings.data?.tags.nodes ?? []).map((item) => [item.tag.id, item.tag.display]));
    return (limits?.allowedParentalRatingIds ?? []).map((id) => names.get(id)).filter(Boolean);
  });

  // ---- Profile ----
  const updateProfile = graphql(`
    mutation UpdateProfile($name: String!) { updateProfile(name: $name) { ...UserFields } }
  `);
  const setPicture = graphql(`
    mutation SetProfilePicture($image: String!) { setProfilePicture(image: $image) { ...UserFields } }
  `);
  const removePicture = graphql(`
    mutation RemoveProfilePicture { removeProfilePicture { ...UserFields } }
  `);
  const changeUsername = graphql(`
    mutation ChangeUsername($username: String!, $password: String!) { changeUsername(username: $username, currentPassword: $password) { ...UserFields } }
  `);
  // Blank when they have no name of their own, so the field shows what clearing it means.
  let name = $state(app.viewer.name === app.viewer.username ? "" : app.viewer.name);
  let savingName = $state(false);
  let picking = $state(false);
  let fileInput = $state();

  async function saveName(event) {
    event.preventDefault();
    savingName = true;
    const result = await attempt(() => updateProfile.mutate({ name }), "Name saved");
    savingName = false;
    if (result) app.viewer = result.data.updateProfile;
  }

  async function pick(event) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    picking = true;
    const result = await attempt(async () => setPicture.mutate({ image: await pictureForUpload(file) }), "Picture saved");
    picking = false;
    if (result) app.viewer = result.data.setProfilePicture;
  }

  async function dropPicture() {
    const result = await attempt(() => removePicture.mutate(null), "Picture removed");
    if (result) app.viewer = result.data.removeProfilePicture;
  }

  let renaming = $state(false);
  let rename = $state({ username: "", password: "" });
  let savingUsername = $state(false);
  function openRename() { rename = { username: app.viewer.username, password: "" }; renaming = true; }
  async function saveUsername(event) {
    event.preventDefault();
    savingUsername = true;
    const result = await attempt(() => changeUsername.mutate({ username: rename.username.trim(), password: rename.password }), "Username changed");
    savingUsername = false;
    if (!result) return;
    app.viewer = result.data.changeUsername;
    renaming = false;
  }

  // ---- Password ----
  let password = $state({ current: "", next: "", confirm: "" });
  let changing = $state(false);
  let mismatch = $derived(password.confirm.length > 0 && password.next !== password.confirm);

  async function changePassword(event) {
    event.preventDefault();
    if (password.next !== password.confirm) return;
    changing = true;
    const ok = await attempt(() => changePasswordMutation.mutate({ current: password.current, next: password.next }), "Password changed — other devices will need to sign in again");
    changing = false;
    if (ok) { password = { current: "", next: "", confirm: "" }; refetch(account); }
  }

  // ---- PIN ----
  const setPinMutation = graphql(`
    mutation SetPin($pin: String!, $password: String!) { setPin(pin: $pin, currentPassword: $password) { ...UserFields } }
  `);
  const removePinMutation = graphql(`
    mutation RemovePin($password: String!) { removePin(currentPassword: $password) { ...UserFields } }
  `);
  let pinOpen = $state(false);
  let removingPin = $state(false);
  let pin = $state({ value: "", password: "" });
  let savingPin = $state(false);
  let pinFits = $derived(/^\d{4,6}$/.test(pin.value));
  function openPin(remove) { pin = { value: "", password: "" }; removingPin = remove; pinOpen = true; }
  async function savePin(event) {
    event.preventDefault();
    savingPin = true;
    const result = removingPin
      ? await attempt(() => removePinMutation.mutate({ password: pin.password }), "PIN removed")
      : await attempt(() => setPinMutation.mutate({ pin: pin.value, password: pin.password }), app.viewer.hasPin ? "PIN changed" : "PIN set — it’s asked for when someone switches to you");
    savingPin = false;
    if (!result) return;
    app.viewer = removingPin ? result.data.removePin : result.data.setPin;
    pinOpen = false;
  }

  // ---- Playback ----
  const setPlaybackPreferences = graphql(`
    mutation SetPlaybackPreferences($input: PlaybackPreferencesInput!) {
      setPlaybackPreferences(input: $input) { ...PlaybackPreferencesFields }
    }
  `);
  const formOf = (prefs) => ({
    quality: prefs.quality,
    autoplayNext: prefs.autoplayNext,
    subtitles: prefs.subtitles,
    subtitleLanguages: prefs.subtitleLanguages.join(", "),
    audioLanguages: prefs.audioLanguages.join(", "),
    skip: { ...DEFAULT_SKIP, ...prefs.skip },
    audiobookSpeed: prefs.audiobookSpeed ?? 1,
    dialogueBoost: prefs.dialogueBoost,
  });
  const SKIPS = [
    { key: "recap", label: "Recaps", hint: "“Previously on” before an episode." },
    { key: "intro", label: "Intros", hint: "Opening titles and theme songs." },
    { key: "credits", label: "Credits", hint: "Credits that run to the end lead to Up next either way." },
    { key: "preview", label: "Previews", hint: "A look at the next episode." },
  ];
  const MODES = [{ value: "ASK", label: "Ask" }, { value: "AUTO", label: "Skip" }, { value: "NEVER", label: "Play" }];
  let playback = $state(formOf(app.playbackPrefs));
  let savingPlayback = $state(false);

  async function savePlayback(event) {
    event.preventDefault();
    const input = {
      quality: playback.quality,
      autoplayNext: playback.autoplayNext,
      subtitles: playback.subtitles,
      subtitleLanguages: splitList(playback.subtitleLanguages),
      audioLanguages: splitList(playback.audioLanguages),
      skip: { recap: playback.skip.recap, intro: playback.skip.intro, credits: playback.skip.credits, preview: playback.skip.preview },
      audiobookSpeed: playback.audiobookSpeed,
      dialogueBoost: playback.dialogueBoost,
    };
    savingPlayback = true;
    const saved = await attempt(() => setPlaybackPreferences.mutate({ input }), "Playback preferences saved");
    if (saved?.data?.setPlaybackPreferences) {
      app.playbackPrefs = saved.data.setPlaybackPreferences;
      playback = formOf(app.playbackPrefs);
    }
    savingPlayback = false;
  }

  // ---- Browsing ----
  async function toggleLibraries(event) {
    const input = event.currentTarget;
    const show = input.checked;
    if (await attempt(() => setPreference.mutate({ key: SHOW_LIBRARIES_KEY, value: show }))) app.showLibraries = show;
    else input.checked = app.showLibraries;
  }

  // ---- Raw preferences ----
  let raw = $state({ key: "", value: "" });
  let rawError = $state("");
  let savingRaw = $state(false);

  function editRaw(preference) {
    raw = { key: preference.key, value: JSON.stringify(preference.value, null, 2) };
    rawError = "";
  }

  async function saveRaw(event) {
    event.preventDefault();
    let value;
    try { value = JSON.parse(raw.value); } catch (cause) { rawError = `Not valid JSON: ${cause.message}`; return; }
    rawError = "";
    savingRaw = true;
    const ok = await attempt(() => setPreference.mutate({ key: raw.key.trim(), value }), `Saved “${raw.key.trim()}”`);
    savingRaw = false;
    if (ok) raw = { key: "", value: "" };
  }

  async function removeRaw(preference) {
    if (!(await confirmAction({ title: `Delete “${preference.key}”?`, message: "Clients fall back to their defaults for this setting.", confirmLabel: "Delete", danger: true }))) return;
    await attempt(() => deletePreference.mutate({ key: preference.key }), "Preference deleted");
  }

  const preview = (value) => { const text = JSON.stringify(value); return text.length > 80 ? `${text.slice(0, 80)}…` : text; };
</script>

{#if ($account.fetching && !$account.data)}
  <div class="grid" aria-busy="true">
    <div class="panel"><div class="skeleton head"></div>{#each Array(3) as _}<div class="skeleton line"></div>{/each}</div>
    <div class="quick">
      {#each [3, 2, 3] as lines}
        <div class="panel"><div class="skeleton head"></div>{#each Array(lines) as _}<div class="skeleton line"></div>{/each}</div>
      {/each}
    </div>
    <div class="panel"><div class="skeleton head"></div>{#each Array(2) as _}<div class="skeleton line"></div>{/each}</div>
  </div>
{:else if data}
  <div class="grid stagger">
    <section class="panel" style:--i={0}>
      <header class="panel-head">
        <span class="panel-icon"><UserCircle size={19} /></span>
        <div><h2>Your profile</h2><p>How you appear to everyone on this server</p></div>
      </header>
      <div class="profile">
        <div class="picture">
          <Avatar user={app.viewer} size={96} />
          <div class="picture-actions">
            <input bind:this={fileInput} type="file" accept="image/*" hidden onchange={pick} />
            <button type="button" class="btn sm" disabled={picking} onclick={() => fileInput.click()}>{#if picking}<span class="spinner sm"></span>{:else}<Camera size={15} />{/if}{app.viewer.avatarUrl ? "Change" : "Add a picture"}</button>
            {#if app.viewer.avatarUrl}<button type="button" class="btn ghost sm" onclick={dropPicture}>Remove</button>{/if}
          </div>
        </div>
        <div class="identity">
          <form class="field" onsubmit={saveName}>
            <label for="profile-name">Name</label>
            <div class="inline">
              <input id="profile-name" bind:value={name} placeholder={app.viewer.username} maxlength="100" autocomplete="name" />
              <button class="btn primary" disabled={savingName}>{#if savingName}<span class="spinner sm"></span>{/if}Save</button>
            </div>
            <small>Leave it blank to go by your username.</small>
          </form>
          <div class="field">
            <span>Username, for signing in</span>
            <div class="inline">
              <strong class="username">{app.viewer.username}</strong>
              <button type="button" class="btn" onclick={openRename}>Change</button>
            </div>
          </div>
        </div>
      </div>
    </section>

    <div class="quick" style:--i={1}>
      <section class="panel">
        <header class="panel-head">
          <span class="panel-icon"><Numpad size={19} /></span>
          <div><h2>Profile PIN</h2><p>{app.viewer.hasPin ? "Asked for when someone switches to you" : "For a TV or tablet you share"}</p></div>
        </header>
        <p class="note">A PIN keeps your profile yours on a TV or tablet you share. It’s asked for when someone switches to you there, and never signs anyone in on its own: your password still does that.</p>
        <div class="form-actions">
          {#if app.viewer.hasPin}<button type="button" class="btn ghost sm" onclick={() => openPin(true)}>Remove PIN</button>{/if}
          <button type="button" class="btn sm" class:primary={!app.viewer.hasPin} onclick={() => openPin(false)}>{app.viewer.hasPin ? "Change PIN" : "Set a PIN"}</button>
        </div>
      </section>

      <section class="panel">
        <header class="panel-head">
          <span class="panel-icon"><Books size={19} /></span>
          <div><h2>Browsing</h2><p>NoFlex browses by movies, shows and other content types across your libraries</p></div>
        </header>
        <label class="toggle"><input type="checkbox" class="switch" checked={app.showLibraries} onchange={toggleLibraries} /><span><strong>Show libraries in the sidebar</strong><small>List each library too, for browsing by where files live.</small></span></label>
      </section>

      <section class="panel">
        <header class="panel-head">
          <span class="panel-icon"><ShieldCheck size={19} /></span>
          <div><h2>Playback limits</h2><p>Set by your server’s administrator</p></div>
        </header>
        <dl class="facts">
          <div><dt>Content ratings</dt><dd>{#if !limits.allowedParentalRatingIds.length}Every rating{:else if ratingNames.length}{ratingNames.join(", ")}{:else}{limits.allowedParentalRatingIds.length} allowed{/if}</dd></div>
          <div><dt>Unrated titles</dt><dd>{limits.allowUnrated ? "Visible" : "Hidden"}</dd></div>
          <div><dt>Stream bitrate</dt><dd>{limits.maxStreamBitrateBps ? `Up to ${Math.round(limits.maxStreamBitrateBps / 100_000) / 10} Mbps` : "No cap"}</dd></div>
          <div><dt>Simultaneous transcodes</dt><dd>{limits.maxConcurrentTranscodes ?? "Server default"}</dd></div>
        </dl>
      </section>
    </div>

    <section class="panel" style:--i={2}>
      <header class="panel-head">
        <span class="panel-icon"><Lock size={19} /></span>
        <div><h2>Password</h2><p>Changing it signs out every other device</p></div>
      </header>
      <form class="stack" onsubmit={changePassword}>
        <div class="form-grid">
          <label class="field">Current password<input type="password" bind:value={password.current} autocomplete="current-password" required /></label>
          <label class="field">New password<input type="password" bind:value={password.next} autocomplete="new-password" minlength="8" required /><small>At least 8 characters.</small></label>
          <label class="field">Confirm new password<input type="password" bind:value={password.confirm} autocomplete="new-password" required aria-invalid={mismatch} aria-describedby="pw-mismatch" />{#if mismatch}<small id="pw-mismatch" class="error">Passwords don’t match yet.</small>{/if}</label>
        </div>
        <div class="form-actions"><button class="btn primary sm" disabled={changing || mismatch || !password.current || password.next.length < 8}>{#if changing}<span class="spinner sm"></span>{/if}Update password</button></div>
      </form>
    </section>

    <section class="panel" style:--i={3}>
      <header class="panel-head">
        <span class="panel-icon"><Gear size={19} /></span>
        <div><h2>Playback preferences</h2><p>Synced to your account, so every NoFlex client can honour them</p></div>
      </header>
      <form class="stack" onsubmit={savePlayback}>
        <div class="form-grid">
          <label class="field" for="pref-quality">Streaming quality<Select id="pref-quality" bind:value={playback.quality} items={QUALITIES} label="Streaming quality" /></label>
          <label class="field">Preferred audio languages<input bind:value={playback.audioLanguages} placeholder="en, ja" /><small>Comma-separated, most preferred first. Then each device’s own language.</small></label>
          <label class="field">Preferred subtitle languages<input bind:value={playback.subtitleLanguages} placeholder="en" /><small>Used when subtitles are on.</small></label>
        </div>
        <div class="toggles">
          <label class="toggle"><input type="checkbox" class="switch" bind:checked={playback.autoplayNext} /><span><strong>Autoplay next episode</strong><small>Roll straight into the next episode or track.</small></span></label>
          <label class="toggle"><input type="checkbox" class="switch" bind:checked={playback.subtitles} /><span><strong>Subtitles on by default</strong><small>Pick a matching track when one exists.</small></span></label>
          <label class="toggle"><input type="checkbox" class="switch" bind:checked={playback.dialogueBoost} /><span><strong>Dialogue boost</strong><small>Lift speech above music and effects, and even out loud scenes.</small></span></label>
        </div>
        <div class="skips" id="skip" role="group" aria-labelledby="skip-head">
          <div class="skip-head"><strong id="skip-head">Recaps, intros and credits</strong><small>Ask shows a button to skip; Skip jumps past it once, so going back plays it; Play shows nothing.</small></div>
          {#each SKIPS as row (row.key)}
            <div class="skip-row">
              <span><strong>{row.label}</strong><small>{row.hint}</small></span>
              <Segmented bind:value={playback.skip[row.key]} size="sm" label={row.label} items={MODES} />
            </div>
          {/each}
        </div>
        <div class="skips">
          <div class="skip-row">
            <span><strong>Audiobook speed</strong><small>Where a book starts until you set its own speed in the player.</small></span>
            <StepSelector compact value={playback.audiobookSpeed} stepper={SPEED_STEPPER} format={speedLabel} onchange={(speed) => (playback.audiobookSpeed = speed)} label="Audiobook speed" />
          </div>
        </div>
        <div class="form-actions"><button class="btn primary sm" disabled={savingPlayback}>{#if savingPlayback}<span class="spinner sm"></span>{/if}Save preferences</button></div>
      </form>

      <details class="advanced">
        <summary><CaretRight size={15} />Advanced <span class="faint">· {preferences.length} stored {preferences.length === 1 ? "key" : "keys"}</span></summary>
        <div class="advanced-body">
          {#if preferences.length}
            <ul class="list prefs">
              {#each preferences as preference (preference.key)}
                <li>
                  <span class="pref"><code>{preference.key}</code><small class="mono">{preview(preference.value)}</small></span>
                  <small class="when">{date(preference.updatedAt)}</small>
                  <button class="icon-btn sm" aria-label="Edit {preference.key}" onclick={() => editRaw(preference)}><PencilSimple size={15} /></button>
                  <button class="icon-btn sm" aria-label="Delete {preference.key}" onclick={() => removeRaw(preference)}><Trash size={15} /></button>
                </li>
              {/each}
            </ul>
          {:else}
            <p class="empty-note">No preferences stored yet.</p>
          {/if}
          <form class="raw" onsubmit={saveRaw}>
            <label class="field">Key<input bind:value={raw.key} required placeholder="player.theme" spellcheck="false" autocomplete="off" /></label>
            <label class="field">JSON value<textarea class="mono" bind:value={raw.value} required rows="4" placeholder={'true, "dark" or { "any": "object" }'} spellcheck="false" aria-invalid={!!rawError} aria-describedby="raw-error"></textarea>{#if rawError}<small id="raw-error" class="error">{rawError}</small>{/if}</label>
            <div class="form-actions">
              {#if raw.key || raw.value}<button type="button" class="btn ghost sm" onclick={() => { raw = { key: "", value: "" }; rawError = ""; }}>Clear</button>{/if}
              <button class="btn sm" disabled={savingRaw || !raw.key.trim()}>{#if savingRaw}<span class="spinner sm"></span>{/if}Save key</button>
            </div>
          </form>
        </div>
      </details>
    </section>

    <DeleteAccount />
  </div>
{/if}

<Dialog bind:open={pinOpen} title={removingPin ? "Remove your PIN" : app.viewer.hasPin ? "Change your PIN" : "Set a PIN"} description={removingPin ? "Anyone on a device you share will be able to switch to your profile." : "4 to 6 digits, so it can be typed with a TV remote."} width={440}>
  <form id="pin-form" class="stack" onsubmit={savePin}>
    {#if !removingPin}<label class="field">PIN<input class="pin-input" bind:value={pin.value} inputmode="numeric" pattern="[0-9]{'{'}4,6{'}'}" maxlength="6" autocomplete="off" required /></label>{/if}
    <label class="field">Current password<input type="password" bind:value={pin.password} autocomplete="current-password" /><small>Leave it blank if you only sign in through another service.</small></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (pinOpen = false)}>Cancel</button>
    <button class="btn" class:primary={!removingPin} class:danger={removingPin} form="pin-form" disabled={savingPin || (!removingPin && !pinFits)}>{#if savingPin}<span class="spinner sm"></span>{/if}{removingPin ? "Remove PIN" : "Save PIN"}</button>
  {/snippet}
</Dialog>

<Dialog bind:open={renaming} title="Change your username" description="You’ll sign in with the new one from now on. Devices already signed in stay signed in." width={440}>
  <form id="rename-form" class="stack" onsubmit={saveUsername}>
    <label class="field">New username<input bind:value={rename.username} autocomplete="username" autocapitalize="none" spellcheck="false" required /></label>
    <label class="field">Current password<input type="password" bind:value={rename.password} autocomplete="current-password" /><small>Leave it blank if you only sign in through another service.</small></label>
  </form>
  {#snippet footer()}
    <button class="btn ghost" onclick={() => (renaming = false)}>Cancel</button>
    <button class="btn primary" form="rename-form" disabled={savingUsername || !rename.username.trim() || rename.username.trim() === app.viewer.username}>{#if savingUsername}<span class="spinner sm"></span>{/if}Change username</button>
  {/snippet}
</Dialog>

<style>
  .grid { display: grid; gap: 18px; }
  /* Small settings share a row and a height, so none is a stub beside a tall one. */
  .quick { display: flex; flex-wrap: wrap; gap: 18px; }
  .quick > .panel { flex: 1 1 300px; display: flex; flex-direction: column; }
  .quick .form-actions { margin-top: auto; padding-top: 14px; }
  .note { color: var(--text-2); font-size: 0.92rem; }
  .profile { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 16px 28px; align-items: center; }
  @media (max-width: 560px) { .profile { grid-template-columns: minmax(0, 1fr); } }
  .picture { display: grid; justify-items: center; gap: 12px; }
  .picture-actions { display: flex; flex-wrap: wrap; justify-content: center; gap: 6px; }
  .identity { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr)); gap: 18px 28px; align-items: start; }
  .inline { display: flex; align-items: center; gap: 8px; min-height: 42px; }
  .inline input { flex: 1; min-width: 0; }
  .inline .btn { flex: none; }
  .username { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 0.96rem; font-weight: 600; color: var(--text); }
  .pin-input { font-family: ui-monospace, "SF Mono", Menlo, monospace; letter-spacing: 0.4em; font-size: 1.1rem !important; }
  .skeleton.head { height: 38px; width: 60%; margin-bottom: 22px; border-radius: 11px; }
  .skeleton.line { height: 16px; margin-top: 14px; border-radius: 6px; }
  .skeleton.line:nth-child(odd) { width: 72%; }
  .facts { display: grid; grid-template-columns: 1fr 1fr; gap: 18px 24px; }
  dt { font-size: 0.74rem; letter-spacing: 0.1em; text-transform: uppercase; color: var(--text-3); margin-bottom: 4px; }
  dd { font-size: 0.96rem; font-weight: 550; }
  .error { color: var(--danger) !important; }
  .toggles { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr)); gap: 10px; }
  .toggle { display: flex; align-items: flex-start; gap: 14px; padding: 14px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); cursor: pointer; transition: border-color var(--t); }
  .toggle:hover { border-color: var(--line-strong); }
  .toggle span { display: grid; gap: 2px; }
  .toggle strong { font-size: 0.92rem; font-weight: 600; }
  .toggle small { color: var(--text-3); font-size: 0.82rem; }
  .advanced { margin-top: 22px; border-top: 1px solid var(--line); padding-top: 14px; }
  .advanced summary { display: inline-flex; align-items: center; gap: 8px; cursor: pointer; font-weight: 600; font-size: 0.9rem; color: var(--text-2); list-style: none; border-radius: 8px; }
  .advanced summary::-webkit-details-marker { display: none; }
  .advanced summary :global(svg) { transition: transform var(--t) var(--ease-out); }
  .advanced[open] summary :global(svg) { transform: rotate(90deg); }
  .advanced summary:hover { color: var(--text); }
  .advanced-body { display: grid; gap: 18px; margin-top: 14px; animation: fade-up 300ms var(--ease-out); }
  .prefs li { gap: 10px; padding-block: 9px; }
  .pref { flex: 1; display: grid; min-width: 0; gap: 2px; }
  .pref code { font-size: 0.86rem; color: var(--text); }
  .pref small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .when { white-space: nowrap; }
  .raw { display: grid; grid-template-columns: minmax(160px, 1fr) 2fr; gap: 12px; align-items: start; }
  .raw .form-actions { grid-column: 1 / -1; }
  textarea.mono { font-size: 0.84rem; }
  @media (max-width: 620px) { .raw, .facts { grid-template-columns: 1fr; } .when { display: none; } }
  .skips { display: grid; gap: 10px; margin-top: 4px; padding-top: 16px; border-top: 1px solid var(--line); min-width: 0; }
  .skip-head { display: grid; gap: 2px; margin-bottom: 6px; }
  .skip-head strong, .skip-row strong { font-size: 0.92rem; font-weight: 600; }
  .skips small { color: var(--text-3); font-size: 0.82rem; font-weight: 400; }
  .skip-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  .skip-row > span { display: grid; gap: 1px; min-width: 0; }
</style>
