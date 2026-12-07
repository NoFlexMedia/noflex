<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  type Section = "playback" | "player" | "tv" | "smart" | "account";
  let last: { key: string; section: Section } | undefined;
</script>

<script lang="ts">
  import { tick, untrack } from "svelte";
  import { hasFocus, type ElementNode } from "sveltetv";
  import { Column, Row } from "sveltetv/primitives";
  import { useNavigate, type RouteProps } from "sveltetv/primitives/router";
  import { deviceBrand, type DeviceBrand } from "$devices";
  import { languageName } from "$format";
  import { SUBTITLE_PLACES, subtitlePlace, type PlaybackPreferences } from "$player";
  import type { StreamingQuality } from "$quality";
  import type { Choice } from "$tracks";
  import AuthQr from "$components/AuthQr.svelte";
  import Button from "$components/Button.svelte";
  import ChangeServerButton from "$components/ChangeServerButton.svelte";
  import Icon from "$components/Icon.svelte";
  import ProfileAvatar from "$components/ProfileAvatar.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { bytes } from "$lib/format.js";
  import { request } from "$lib/graphql.svelte.js";
  import { MY_DEVICES, MY_SMART_MARKS, PREPARED_VERSIONS, UNMARK_FOR_SMART_TRANSCODING, UPDATE_DEVICE } from "$lib/graphql/documents.js";
  import { host } from "$lib/host.js";
  import { player } from "$lib/playback.svelte.js";
  import { app, logout, savePlaybackPrefs, setShowLibraries, switchProfile, thisDeviceId } from "$lib/session.svelte.js";
  import { changeSetting, settings, SKIP_STEPS, type DeviceSettings } from "$lib/settings.svelte.js";
  import { serverOrigin } from "$lib/tokens.js";
  import type { Device, PreparedVersion, SmartMark, SmartMarkState } from "$lib/types.js";
  import { attempt, poll } from "$lib/ui.svelte.js";
  import { color, PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "../theme.js";

  const SECTIONS_WIDTH = 340;
  const GAP = 48;
  const PANEL_WIDTH = PAGE_WIDTH - SECTIONS_WIDTH - GAP - 64;
  const BODY_Y = 164;
  const BODY_HEIGHT = SCREEN.height - BODY_Y - 28;
  const MARK_POLL_MS = 5000;
  const PROFILE_QR = 170;

  const SECTIONS = [
    { id: "playback", label: "Playback", icon: "play" },
    { id: "player", label: "Player", icon: "sliders-horizontal" },
    { id: "tv", label: "This TV", icon: "television" },
    { id: "smart", label: "Smart transcoding", icon: "sparkle" },
    { id: "account", label: "Account", icon: "user" },
  ] as const;
  const QUALITIES: Choice[] = [
    { value: "AUTO", label: "Best this TV can play" },
    { value: "ORIGINAL", label: "Original", hint: "Full quality until you pick another" },
    { value: "UP_TO_2160P", label: "Up to 4K" },
    { value: "UP_TO_1080P", label: "Up to 1080p" },
    { value: "UP_TO_720P", label: "Up to 720p" },
    { value: "UP_TO_480P", label: "Up to 480p", hint: "Data saver" },
  ];
  const LANGUAGES = ["en", "es", "fr", "de", "it", "pt", "nl", "sv", "pl", "ru", "ja", "ko", "zh", "hi", "ar", "tr"];
  const languageChoices = (none: string): Choice[] => [{ value: "", label: none }, ...LANGUAGES.map((code) => ({ value: code, label: languageName(code) }))];
  const PREPARE: Choice[] = [
    { value: "", label: "Best it can play" },
    { value: "20000000", label: "Up to 20 Mbps" },
    { value: "8000000", label: "Up to 8 Mbps" },
    { value: "4000000", label: "Up to 4 Mbps" },
  ];
  const MARK_STATES: Record<SmartMarkState, string> = {
    WAITING: "In the queue", PREPARING: "Preparing", READY: "Ready", NOT_NEEDED: "Plays as it is",
    TOO_LARGE: "Too large for this server", NO_DEVICES: "No device has it on", NO_SPACE: "Waiting for space",
    FAILED: "Failed. Unmark to retry", DISABLED: "Off on this server",
  };
  const SKIPS: Choice[] = SKIP_STEPS.map((seconds) => ({ value: String(seconds), label: `${seconds} seconds` }));
  const COUNTDOWNS: Choice[] = [5, 10, 20, 30].map((seconds) => ({ value: String(seconds), label: `${seconds} seconds` }));
  const CAPTION_SIZES: Choice[] = [{ value: "small", label: "Small" }, { value: "medium", label: "Medium" }, { value: "large", label: "Large" }];
  const CAPTION_BACKS: Choice[] = [{ value: "none", label: "None" }, { value: "dim", label: "Dimmed" }, { value: "solid", label: "Solid" }];
  const CAPTION_PLACES: Choice[] = Object.entries(SUBTITLE_PLACES).map(([value, label]) => ({ value, label }));
  const labelOf = (choices: Choice[], value: string) => choices.find((choice) => choice.value === value)?.label ?? value;
  // A language picked here goes first; any others set from a browser stay behind it.
  const putFirst = (list: readonly string[], first: string) => first ? [first, ...list.filter((item) => item !== first)] : [];
  // App Review rejects Apple marks in the NativeScript build.
  const appleMarks = __TARGET__ !== "nativescript";
  const BRAND_ICONS: Record<DeviceBrand, string> = {
    android: "android-logo-fill", appletv: appleMarks ? "apple-logo-fill" : "television", archlinux: "mark-archlinux", brave: "mark-brave", browser: "browser", chrome: "mark-chrome", debian: "mark-debian", desktop: "desktop",
    duckduckgo: "mark-duckduckgo", fedora: "mark-fedora", firefox: "mark-firefox", gamepad: "game-controller", googletv: "mark-googletv", laptop: "laptop", linux: "linux-logo-fill", linuxmint: "mark-linuxmint", mac: appleMarks ? "apple-logo-fill" : "desktop",
    manjaro: "mark-manjaro", nixos: "mark-nixos", nvidia: "mark-nvidia", opensuse: "mark-opensuse", opera: "mark-opera", phone: "device-mobile", playstation: "mark-playstation", popos: "mark-popos",
    safari: appleMarks ? "mark-safari" : "browser", steamdeck: "mark-steamdeck", tablet: "device-tablet", television: "television", ubuntu: "mark-ubuntu", vivaldi: "mark-vivaldi", windows: "windows-logo-fill",
  };

  interface Picker { title: string; choices: Choice[]; value: string; pick: (value: string) => void }
  let { location }: RouteProps = $props();
  const navigate = useNavigate();
  const key = untrack(() => location.key);
  const initial = last?.key === key ? last.section : "playback";
  let section = $state<Section>(initial);
  let picker = $state.raw<Picker | null>(null);
  let devices = $state.raw<Device[] | null>(null);
  let marks = $state.raw<SmartMark[]>([]);
  let prepared = $state.raw<PreparedVersion[]>([]);
  let panel = $state.raw<ElementNode>();
  let sections = $state.raw<ElementNode>();
  let loadingMarks = false;
  let marksRevision = 0;

  const prefs = $derived(app.playbackPrefs);
  const here = $derived(devices?.find((item) => item.id === thisDeviceId()));
  const marksMoving = $derived(section === "smart" && marks.some((mark) => mark.state === "WAITING" || mark.state === "PREPARING"));

  $effect(() => {
    if (player.current) picker = null;
  });

  $effect(() => {
    const viewer = app.viewer?.id;
    if (!viewer) return;
    let stale = false;
    void request(MY_DEVICES).then((data) => { if (!stale) devices = data.myDevices; }, () => { if (!stale) devices = []; });
    return () => { stale = true; };
  });

  async function loadMarks() {
    if (loadingMarks) return;
    loadingMarks = true;
    const revision = marksRevision;
    try {
      await Promise.all([
        request(MY_SMART_MARKS).then((data) => { if (revision === marksRevision) marks = data.mySmartTranscodeMarks; }, () => {}),
        request(PREPARED_VERSIONS).then((data) => { prepared = data.preparedVersions; }, () => {}),
      ]);
    } finally { loadingMarks = false; }
  }

  $effect(() => {
    last = { key, section };
    if (section === "smart") void loadMarks();
  });
  // A TV left on this section should idle once every mark has settled.
  $effect(() => {
    if (marksMoving) return poll(() => void loadMarks(), MARK_POLL_MS);
  });

  const savePlayback = (change: Partial<PlaybackPreferences>) => attempt(() => savePlaybackPrefs(change));
  const saveDevice = (device: Device, change: Record<string, unknown>) => attempt(async () => {
    const data = await request(UPDATE_DEVICE, { id: device.id, ...change });
    devices = (devices ?? []).map((item) => item.id === device.id ? { ...item, ...data.updateDevice } : item);
  });
  const device = <K extends keyof DeviceSettings>(name: K, value: DeviceSettings[K]) => changeSetting(name, value);
  const choose = (title: string, choices: Choice[], value: string, pick: Picker["pick"]) => {
    if (!player.current) picker = { title, choices, value, pick };
  };
  const markKey = (mark: SmartMark) => `mark:${mark.work.id}:${mark.device?.id ?? ""}`;
  const markTitle = ({ work }: SmartMark) => work.kind === "SEASON" && work.seriesTitle ? `${work.seriesTitle} · ${work.title}` : work.title;

  function pickOption(value: string) {
    const open = picker;
    picker = null;
    open?.pick(value);
  }

  function markOptions(mark: SmartMark) {
    choose(markTitle(mark), [
      { value: "open", label: "Go to this title" },
      { value: "unmark", label: "Unmark", hint: "Keeps what’s already prepared" },
    ], "", (value) => {
      if (value === "open") navigate(`/works/${mark.work.id}`);
      else void unmark(mark);
    });
  }

  function unmark(mark: SmartMark) {
    return attempt(async () => {
      await request(UNMARK_FOR_SMART_TRANSCODING, { work: mark.work.id, device: mark.device?.id ?? null });
      marksRevision += 1;
      const id = markKey(mark);
      const target = panel;
      const index = target?.children.findIndex((child) => child.id === id && hasFocus(child)) ?? -1;
      marks = marks.filter((item) => markKey(item) !== id);
      await tick();
      if (!target || target !== panel || index < 0) return;
      const children = target.children;
      const start = Math.min(index, children.length - 1);
      const next = children.slice(start).find((child) => !child.skipFocus) ?? children.slice(0, start).reverse().find((child) => !child.skipFocus);
      if (next) next.setFocus();
      else sections?.setFocus();
    });
  }
</script>

{#snippet note(text: string, height = 40)}
  <text width={PANEL_WIDTH} {height} contain="width" lineHeight={32} fontSize={22} color={color.text3} skipFocus={true}>{text}</text>
{/snippet}

{#snippet heading(text: string)}
  <text width={PANEL_WIDTH} height={44} lineHeight={44} fontSize={type.caption} fontWeight={weight.semibold} color={color.text2} skipFocus={true}>{text}</text>
{/snippet}

<view width={SCREEN.width} height={SCREEN.height} forwardFocus={0}>
  <Row x={PAGE_X} y={BODY_Y} width={PAGE_WIDTH - 64} height={BODY_HEIGHT} gap={GAP} scroll="none">
    <Column ref={(node) => { sections = node; }} width={SECTIONS_WIDTH} height={SECTIONS.length * 80} gap={8} selected={SECTIONS.findIndex((item) => item.id === initial)} scroll="none">
      {#each SECTIONS as item (item.id)}
        <SettingsRow id={`settings:${item.id}`} width={SECTIONS_WIDTH} kind="section" label={item.label} icon={item.icon} selected={section === item.id} autofocus={initial === item.id} onFocus={() => { section = item.id; }} onPress={() => { panel?.setFocus(); }} />
      {/each}
    </Column>
    <view width={PANEL_WIDTH} height={BODY_HEIGHT} clipping forwardFocus={0}>
      {#key section}
        <Column id={`settings-panel:${section}`} ref={(node) => { panel = node; }} width={PANEL_WIDTH} height={BODY_HEIGHT} gap={10} scroll="auto">
          {#if section === "playback"}
            {@render note("These follow you to every device you sign in on.")}
            <SettingsRow width={PANEL_WIDTH} label="Streaming quality" detail="Lower this if playback stalls" value={labelOf(QUALITIES, prefs.quality)} onPress={() => choose("Streaming quality", QUALITIES, prefs.quality, (value) => void savePlayback({ quality: value as StreamingQuality }))} />
            <SettingsRow width={PANEL_WIDTH} label="Play the next episode automatically" detail="When the credits start" checked={prefs.autoplayNext} onPress={() => void savePlayback({ autoplayNext: !prefs.autoplayNext })} />
            <SettingsRow width={PANEL_WIDTH} label="Audio language" detail="When a title has a choice" value={prefs.audioLanguages[0] ? languageName(prefs.audioLanguages[0]) : "This TV’s language"} onPress={() => choose("Audio language", languageChoices("This TV’s language"), prefs.audioLanguages[0] ?? "", (value) => void savePlayback({ audioLanguages: putFirst(prefs.audioLanguages, value) }))} />
            <SettingsRow width={PANEL_WIDTH} label="Start with subtitles on" checked={prefs.subtitles} onPress={() => void savePlayback({ subtitles: !prefs.subtitles })} />
            <SettingsRow width={PANEL_WIDTH} label="Subtitle language" value={prefs.subtitleLanguages[0] ? languageName(prefs.subtitleLanguages[0]) : "The title’s default"} onPress={() => choose("Subtitle language", languageChoices("The title’s default"), prefs.subtitleLanguages[0] ?? "", (value) => void savePlayback({ subtitleLanguages: putFirst(prefs.subtitleLanguages, value) }))} />
          {:else if section === "player"}
            {@render note("These stay on this TV.")}
            <SettingsRow width={PANEL_WIDTH} label="Skip intros and recaps" detail="Where the server has found them. Credits always ask." checked={settings.autoSkip} onPress={() => device("autoSkip", !settings.autoSkip)} />
            <SettingsRow width={PANEL_WIDTH} label="Blurred background" detail="The title’s art around a picture that doesn’t fill the screen. Off leaves it black." checked={settings.playerBackdrop} onPress={() => device("playerBackdrop", !settings.playerBackdrop)} />
            <SettingsRow width={PANEL_WIDTH} label="Skip by" detail="Each press of Left or Right" value={labelOf(SKIPS, String(settings.skipStep))} onPress={() => choose("Skip by", SKIPS, String(settings.skipStep), (value) => device("skipStep", Number(value)))} />
            <SettingsRow width={PANEL_WIDTH} label="Wait before the next episode" value={labelOf(COUNTDOWNS, String(settings.upNextSeconds))} onPress={() => choose("Wait before the next episode", COUNTDOWNS, String(settings.upNextSeconds), (value) => device("upNextSeconds", Number(value)))} />
            <SettingsRow width={PANEL_WIDTH} label="Subtitle size" value={labelOf(CAPTION_SIZES, settings.captionSize)} onPress={() => choose("Subtitle size", CAPTION_SIZES, settings.captionSize, (value) => device("captionSize", value as DeviceSettings["captionSize"]))} />
            <SettingsRow width={PANEL_WIDTH} label="Subtitle background" value={labelOf(CAPTION_BACKS, settings.captionBackground)} onPress={() => choose("Subtitle background", CAPTION_BACKS, settings.captionBackground, (value) => device("captionBackground", value as DeviceSettings["captionBackground"]))} />
            <SettingsRow width={PANEL_WIDTH} label="Subtitle position" value={labelOf(CAPTION_PLACES, settings.captionPlace)} onPress={() => choose("Subtitle position", CAPTION_PLACES, settings.captionPlace, (value) => device("captionPlace", subtitlePlace(value)))} />
          {:else if section === "tv"}
            <view width={PANEL_WIDTH} height={92} skipFocus={true}>
              <Icon name={BRAND_ICONS[deviceBrand(host.deviceName(), host.clientName)]} size={56} y={10} />
              <text x={80} y={6} width={PANEL_WIDTH - 80} contain="width" maxLines={1} fontSize={type.lead} fontWeight={weight.semibold}>{host.deviceName()}</text>
              <text x={80} y={50} fontSize={type.caption} color={color.text2}>How this TV shows up in your device list</text>
            </view>
            <SettingsRow width={PANEL_WIDTH} label="HDR" detail="Turn off if HDR looks wrong here; the server converts it to SDR" checked={settings.allowHdr} onPress={() => device("allowHdr", !settings.allowHdr)} />
          {:else if section === "smart"}
            {#if here}
              {@const me = here}
              <SettingsRow width={PANEL_WIDTH} label="Smart transcoding on this TV" detail="While it’s idle, the server prepares what you’ll likely watch here" checked={me.smartTranscode} onPress={() => void saveDevice(me, { smartTranscode: !me.smartTranscode })} />
              <SettingsRow width={PANEL_WIDTH} label="Quality of prepared versions" value={labelOf(PREPARE, String(me.maxBitrateBps ?? ""))} onPress={() => choose("Quality of prepared versions", PREPARE, String(me.maxBitrateBps ?? ""), (value) => void saveDevice(me, value ? { maxBitrateBps: Number(value) } : { clearMaxBitrate: true }))} />
            {:else if devices}
              {@render note("This TV hasn’t registered with the server yet. It does when it starts.")}
            {/if}
            {@render heading("Marked to watch next")}
            {#if marks.length}
              {@render note("These are prepared first, in this order, until you watch them.")}
              {#each marks as mark (markKey(mark))}
                <SettingsRow id={markKey(mark)} width={PANEL_WIDTH} label={markTitle(mark)} detail={mark.device ? `For ${mark.device.name} only` : "For your devices with smart transcoding on"} value={mark.state === "PREPARING" ? `Preparing ${Math.round(mark.progress * 100)}%` : MARK_STATES[mark.state]} onPress={() => markOptions(mark)} />
              {/each}
            {:else}
              {@render note("Nothing yet. Mark a title from its page, and it’s prepared ahead of anything the server guesses at.", 70)}
            {/if}
            {#if prepared.length}
              {@render heading("Ready to play")}
              {@render note("Already prepared on this server, and used by any device it suits. Unmarking a title doesn’t remove it.", 70)}
              {#each prepared as version (version.id)}
                <SettingsRow id={`prepared:${version.id}`} width={PANEL_WIDTH} label={version.work?.title ?? "A removed title"} detail={version.description} value={bytes(version.sizeBytes)} onPress={() => { if (version.work) navigate(`/works/${version.work.id}`); }} />
              {/each}
            {/if}
          {:else}
            <view width={PANEL_WIDTH} height={PROFILE_QR + 40} skipFocus={true}>
              <view y={8} width={120} height={120}><ProfileAvatar size={120} name={app.viewer?.name ?? ""} url={app.viewer?.avatarUrl} /></view>
              <text x={150} y={18} width={PANEL_WIDTH - PROFILE_QR - 190} contain="width" maxLines={1} fontSize={type.title} fontWeight={weight.semibold}>{app.viewer?.name ?? ""}</text>
              <text x={150} y={76} width={PANEL_WIDTH - PROFILE_QR - 190} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{`${app.viewer?.isAdmin ? "Administrator" : "Member"} · ${app.server?.name ?? "NoFlex"} v${app.server?.version ?? ""}`}</text>
              <text x={150} y={110} width={PANEL_WIDTH - PROFILE_QR - 190} contain="width" maxLines={1} fontSize={22} color={color.text3}>{`Signs in as ${app.viewer?.username ?? ""} · ${serverOrigin() ?? ""}`}</text>
              <view x={PANEL_WIDTH - PROFILE_QR} width={PROFILE_QR} height={PROFILE_QR}><AuthQr size={PROFILE_QR} url={`${serverOrigin() ?? ""}/account?tab=profile`} /></view>
              <text x={PANEL_WIDTH - PROFILE_QR} y={PROFILE_QR + 6} width={PROFILE_QR} contain="width" textAlign="center" fontSize={20} color={color.text3}>Scan to edit</text>
            </view>
            <SettingsRow width={PANEL_WIDTH} label="Show libraries in the navigation" detail="Alongside Movies, TV Shows and the rest" checked={app.showLibraries} onPress={() => void attempt(() => setShowLibraries(!app.showLibraries))} />
            <Row width={PANEL_WIDTH} height={84} gap={20} scroll="none">
              <Button height={76} icon="user-switch" label="Switch profile" onPress={() => void switchProfile()} />
              <Button height={76} icon="sign-out" label="Sign out" onPress={() => void attempt(logout)} />
              <ChangeServerButton disabled={!!player.current} />
            </Row>
            {@render note(app.viewer?.hasPin ? "Switching profile locks yours behind your PIN. Signing out takes only you off this TV; changing server signs everyone out." : "Signing out takes only you off this TV; changing server signs everyone out. A PIN keeps your profile yours here: set one under Profile, in the web client or the apps.", 76)}
            {@render note("Your name, picture, PIN, devices and server administration are in the web client and the apps. The code opens your profile on a phone.", 76)}
          {/if}
        </Column>
      {/key}
    </view>
  </Row>
  <text x={PAGE_X} y={48} fontSize={type.heading} fontWeight={weight.bold}>Settings</text>
  {#if picker && !player.current}
    {@const open = picker}
    <Sheet title={open.title} choices={open.choices} value={open.value} onPick={pickOption} onDismiss={() => { picker = null; }} />
  {/if}
</view>
