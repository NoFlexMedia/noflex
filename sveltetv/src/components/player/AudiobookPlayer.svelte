<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { isElementNode } from "svelte-tv-native";
  import { FocusScope, Row } from "svelte-tv-native/primitives";
  import { timecode } from "$format";
  import {
    CHAPTERS_STEPPER, chaptersLabel, countdownLabel, durationLabel, SLEEP_COARSE_STEPPER, SLEEP_FINE_STEPPER, SLEEP_PRESETS, SPEED_DEFAULT,
    SPEED_PRESETS, SPEED_STEPPER, speedLabel, timeLeftLabel,
  } from "$listening";
  import { audiobook, currentChapter, extendSleep, seek, setRate, setSleep, skip, stepChapter, stop, toggle } from "$lib/audiobook.svelte.js";
  import { chapterTitle } from "$lib/books.js";
  import { host } from "$lib/host.js";
  import { sized } from "$lib/images.js";
  import Button from "$components/Button.svelte";
  import Icon from "$components/Icon.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { chip, color, GUTTER, radius, SCREEN, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";
  import ChoiceSheet from "./ChoiceSheet.svelte";
  import Timeline from "./Timeline.svelte";
  import TransportButton, { TRANSPORT_HEIGHT } from "./TransportButton.svelte";
  import PresetChip from "./PresetChip.svelte";
  import ValueSelector from "./ValueSelector.svelte";

  /** An audiobook, full screen: the cover, the chapter, the whole book's place, and its transport. */
  const book = $derived(audiobook.current);
  const COVER = 560;
  const COVER_X = GUTTER + 96;
  const COVER_Y = 150;
  const INFO_X = COVER_X + COVER + 96;
  const INFO_WIDTH = SCREEN.width - INFO_X - GUTTER - 40;
  const BAR_X = INFO_X;
  const BAR_WIDTH = INFO_WIDTH;
  const SELECTOR_WIDTH = SHEET_WIDTH - 2 * SHEET_PAD;

  type Menu = "chapters" | "speed" | "sleep";
  let menu = $state<Menu | null>(null);
  let root = $state.raw<import("svelte-tv-native").ElementNode>();
  let controls: import("svelte-tv-native").ElementNode | undefined;
  let sleepRow = $state.raw<import("svelte-tv-native").ElementNode>();
  let now = $state(Date.now());
  /** The custom timer being set, and how many chapters "End of" counts. */
  let draftMinutes = $state(30);
  let draftChapters = $state(2);

  const chapter = $derived.by(() => { audiobook.positionMs; book?.chapters; return currentChapter(); });
  const fraction = $derived(book?.totalMs ? Math.min(1, audiobook.positionMs / book.totalMs) : 0);
  const marks = $derived(book?.totalMs ? book.chapters.filter((item) => item.positionMs > 0).map((item) => item.positionMs / book.totalMs) : []);
  const sleepLabel = $derived.by(() => {
    const sleep = audiobook.sleep;
    if (!sleep) return "Sleep";
    if (sleep.kind === "chapters") return chaptersLabel(sleep.until - Math.max(0, chapter.index));
    return countdownLabel(sleep.endsAt - now);
  });
  const chaptersMenu = $derived({
    title: "Chapters", value: String(Math.max(0, chapter.index)),
    choices: (book?.chapters ?? []).map((item, index) => ({ value: String(index), label: chapterTitle(item, index), hint: timecode(item.positionMs) })),
  });
  const chaptersLeft = $derived(book ? Math.max(1, book.chapters.length - Math.max(0, chapter.index)) : 1);

  function pickChapter(value: string) {
    seek(book?.chapters[Number(value)]?.positionMs ?? 0);
    menu = null;
  }

  function openSleep() {
    const sleep = audiobook.sleep;
    if (sleep?.kind === "minutes") draftMinutes = sleep.minutes;
    if (sleep?.kind === "chapters") draftChapters = sleep.count;
    menu = "sleep";
  }

  function startSleep(choice: { minutes: number } | { chapters: number }) {
    setSleep(choice);
    menu = null;
  }

  function mediaKey(event: KeyboardEvent, key?: string) {
    switch (key) {
      case "PlayPause": case "MediaPlayPause": case "Play": case "Pause": if (!event.repeat) toggle(); return true;
      case "Stop": case "MediaStop": stop(); return true;
      case "FastForward": case "MediaFastForward": skip(30); return true;
      case "Rewind": case "MediaRewind": skip(-15); return true;
      case "MediaTrackNext": stepChapter(1); return true;
      case "MediaTrackPrevious": stepChapter(-1); return true;
      default: return false;
    }
  }

  let clock: ReturnType<typeof setInterval> | undefined;
  // The countdown reads to the second.
  onMount(() => { host.keepAwake?.(true); clock = setInterval(() => { now = Date.now(); }, 1000); });
  onDestroy(() => { host.keepAwake?.(false); clearInterval(clock); });
</script>

<FocusScope bind:ref={root} width={SCREEN.width} height={SCREEN.height} zIndex={120}
  onDismiss={() => { stop(); return true; }} onKeyPress={mediaKey}
  initialFocus={() => controls?.children.filter(isElementNode).find((child) => child.id === "book-play") ?? controls}>
  <view width={SCREEN.width} height={SCREEN.height} color={color.bg} skipFocus />
  {#if book?.cover}
    <view width={SCREEN.width} height={SCREEN.height} src={sized(book.cover, 32, 18)} alpha={0.22} skipFocus />
  {/if}
  {#if book}
    <view x={COVER_X} y={COVER_Y} width={COVER} height={COVER} borderRadius={radius.l} color={color.surface2} skipFocus>
      {#if book.cover}
        <view width={COVER} height={COVER} borderRadius={radius.l} src={sized(book.cover, COVER, COVER)} />
      {:else}
        <Icon name="headphones" size={120} x={(COVER - 120) / 2} y={(COVER - 120) / 2} color={color.text3} />
      {/if}
    </view>
    <view x={INFO_X} y={COVER_Y} width={INFO_WIDTH} height={COVER} display="flex" flexDirection="column" justifyContent="flexEnd" gap={14} skipFocus>
      <text fontSize={22} fontWeight={weight.semibold} letterSpacing={3} color={color.text3}>{audiobook.waiting ? "LOADING…" : audiobook.playing ? "LISTENING" : "PAUSED"}</text>
      <text width={INFO_WIDTH} contain="width" maxLines={2} lineHeight={76} fontSize={64} fontWeight={weight.bold}>{book.work.title}</text>
      {#if book.authors}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.body} color={color.text2}>{`by ${book.authors}`}</text>{/if}
      {#if book.narrators}<text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.caption} color={color.text3}>{`Read by ${book.narrators}`}</text>{/if}
      <view width={INFO_WIDTH} height={48} />
      {#if chapter.title}
        <text width={INFO_WIDTH} contain="width" maxLines={1} fontSize={type.lead} fontWeight={weight.semibold} color={color.accent}>{chapter.title}</text>
        <text fontSize={type.caption} color={color.text2}>{`${timecode(Math.max(0, audiobook.positionMs - chapter.start))} of ${timecode(chapter.end - chapter.start)} in this chapter`}</text>
      {/if}
    </view>
    <text x={BAR_X} y={COVER_Y + COVER + 56} fontSize={type.caption} fontWeight={weight.semibold}>{`${timecode(audiobook.positionMs)} / ${timecode(book.totalMs)}`}</text>
    <text x={BAR_X + BAR_WIDTH - 500} y={COVER_Y + COVER + 56} width={500} contain="width" textAlign="right" fontSize={type.caption} color={color.text2}>
      {timeLeftLabel(book.totalMs - audiobook.positionMs, audiobook.rate)}
    </text>
    {#if audiobook.sleep}
      <!-- A running timer stays in sight, with what changes it a press of Up away. -->
      <view x={INFO_X} y={COVER_Y - 8} width={230} height={64} skipFocus>
        <Icon name="moon" size={36} x={0} y={14} color={color.accent} />
        <text x={52} y={14} fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{sleepLabel}</text>
      </view>
      <Row ref={(node) => { sleepRow = node; }} x={INFO_X + 250} y={COVER_Y - 8} width={INFO_WIDTH - 250} height={64} gap={12} scroll="none"
        onDown={() => { controls?.setFocus(); return true; }}>
        <Button label={audiobook.sleep.kind === "minutes" ? "+5 min" : "+1 chapter"} icon="plus" onPress={extendSleep} />
        <Button label="Cancel timer" onPress={() => { setSleep(null); controls?.setFocus(); }} />
      </Row>
    {/if}
    <Timeline x={BAR_X} y={COVER_Y + COVER + 108} width={BAR_WIDTH} played={fraction} buffered={fraction} {marks} zones={[]} active={false} seekBubble={{ phase: "idle", label: "" }} />
    <view x={BAR_X - 6} y={SCREEN.height - 80 - TRANSPORT_HEIGHT} width={BAR_WIDTH + 12} height={TRANSPORT_HEIGHT} forwardFocus={0}>
      <Row ref={(node) => { controls = node; }} x={6} width={BAR_WIDTH} height={TRANSPORT_HEIGHT} gap={14} scroll="none" selected={3}
        onUp={() => { if (!audiobook.sleep || !sleepRow) return false; sleepRow.setFocus(); return true; }}>
        <TransportButton id="book-chapters" icon="list-bullets" label="Chapters" onPress={() => { if (book.chapters.length) menu = "chapters"; }} />
        <TransportButton id="book-previous" icon="skip-back" label="Previous" announce="Previous chapter" onPress={() => stepChapter(-1)} />
        <TransportButton id="book-back" icon="arrow-counter-clockwise" label="Back" announce="Back 15 seconds" iconText="15" onPress={() => skip(-15)} />
        <TransportButton id="book-play" icon={audiobook.playing ? "pause" : "play"} label={audiobook.playing ? "Pause" : "Play"} onPress={toggle} />
        <TransportButton id="book-forward" icon="arrow-clockwise" label="Forward" announce="Forward 30 seconds" iconText="30" onPress={() => skip(30)} />
        <TransportButton id="book-next" icon="skip-forward" label="Next" announce="Next chapter" onPress={() => stepChapter(1)} />
        <TransportButton id="book-speed" icon="gauge" label={audiobook.rate === 1 ? "Speed" : speedLabel(audiobook.rate)} announce="Speed" onPress={() => { menu = "speed"; }} />
        <TransportButton id="book-sleep" icon="moon" label={sleepLabel} announce="Sleep timer" onPress={openSleep} />
      </Row>
    </view>
  {/if}
  {#if menu === "chapters"}
    <ChoiceSheet {...chaptersMenu} onPick={pickChapter} onDismiss={() => { menu = null; }} onKeyPress={mediaKey}
      fallbackFocus={() => controls && !controls.destroyed ? controls : root} />
  {:else if menu === "speed"}
    <Sheet title="Speed" subtitle={timeLeftLabel((book?.totalMs ?? 0) - audiobook.positionMs, audiobook.rate)} portalled={false} page="speed"
      onDismiss={() => { menu = null; }} onKeyPress={mediaKey} fallbackFocus={() => controls && !controls.destroyed ? controls : root}>
      <ValueSelector width={SELECTOR_WIDTH} value={audiobook.rate} format={speedLabel} caption="Speed" hint="Left or Right for 0.05× · hold to go faster"
        presets={SPEED_PRESETS} presetLabel={speedLabel} chosen={SPEED_PRESETS.includes(audiobook.rate) ? audiobook.rate : null} onPreset={setRate}
        stepper={SPEED_STEPPER} onStep={setRate} reset={{ value: SPEED_DEFAULT, label: "Reset to 1×" }} />
    </Sheet>
  {:else if menu === "sleep"}
    <Sheet title="Sleep timer" subtitle={audiobook.sleep ? `Pausing in ${sleepLabel}` : "Pause the book after a while"} portalled={false} page="sleep"
      onDismiss={() => { menu = null; }} onKeyPress={mediaKey} fallbackFocus={() => controls && !controls.destroyed ? controls : root}>
      {#if audiobook.sleep}
        <Row width={SELECTOR_WIDTH} height={64} gap={12} scroll="none" autofocus>
          <Button label={audiobook.sleep.kind === "minutes" ? "+5 min" : "+1 chapter"} icon="plus" onPress={extendSleep} />
          <Button label="Cancel timer" onPress={() => { setSleep(null); menu = null; }} />
        </Row>
      {/if}
      <ValueSelector width={SELECTOR_WIDTH} value={draftMinutes} format={durationLabel} caption="Custom" hint="Left or Right: 1 min · Up or Down: 15 min · OK starts it"
        presets={SLEEP_PRESETS} presetLabel={durationLabel} onPreset={(minutes) => startSleep({ minutes })}
        chosen={audiobook.sleep?.kind === "minutes" && SLEEP_PRESETS.includes(audiobook.sleep.minutes) ? audiobook.sleep.minutes : null}
        stepper={SLEEP_FINE_STEPPER} coarse={SLEEP_COARSE_STEPPER} onStep={(minutes) => { draftMinutes = minutes; }}
        onCommit={(minutes) => startSleep({ minutes })} autofocus={!audiobook.sleep}>
        {#snippet between()}
          {#if book?.chapters.length}
            <Row width={SELECTOR_WIDTH} height={chip.regular.line + 2 * chip.regular.insetY} gap={12} scroll="none">
              <PresetChip label="End of chapter" chosen={audiobook.sleep?.kind === "chapters" && audiobook.sleep.count === 1} onPress={() => startSleep({ chapters: 1 })} />
            </Row>
            {#if chaptersLeft > 1}
              <ValueSelector width={SELECTOR_WIDTH} value={Math.min(draftChapters, chaptersLeft)} format={(count) => `${count} chapters`} caption="Pause at the end of the next"
                hint="Left or Right for one more or less · OK starts it" presets={[]} presetLabel={String} chosen={null} onPreset={() => {}} autofocus={false}
                stepper={{ ...CHAPTERS_STEPPER, min: 2, max: Math.min(CHAPTERS_STEPPER.max, chaptersLeft) }}
                onStep={(count) => { draftChapters = count; }} onCommit={(count) => startSleep({ chapters: count })} />
            {/if}
          {/if}
        {/snippet}
      </ValueSelector>
    </Sheet>
  {/if}
</FocusScope>
