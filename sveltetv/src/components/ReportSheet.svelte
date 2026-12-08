<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Row } from "svelte-tv-native";
  import { OPEN_PROBLEM_REPORT, REPORT_PROBLEM } from "$lib/graphql/documents.js";
  import type { ResultOf } from "$lib/graphql/document.js";
  import { request } from "$lib/graphql.svelte.js";
  import { host } from "$lib/host.js";
  import { capturedLine, CATEGORIES, closeReport, reportHeading, reportSheet, type ProblemCategory, type ReportTarget } from "$lib/reports.svelte.js";
  import { toast } from "$lib/ui.svelte.js";
  import Button from "$components/Button.svelte";
  import KeyboardSheet from "$components/keyboard/KeyboardSheet.svelte";
  import SettingsRow from "$components/SettingsRow.svelte";
  import Sheet from "$components/Sheet.svelte";
  import { color, SHEET_PAD, SHEET_WIDTH, type } from "$theme";

  /** Report a problem: what's wrong, whether someone already said so, and anything to add. */
  let { target, portalled = true }: { target: ReportTarget; portalled?: boolean } = $props();
  const width = SHEET_WIDTH - 2 * SHEET_PAD;
  let category = $state<ProblemCategory | null>(null);
  let description = $state("");
  let typing = $state(false);
  let saving = $state(false);
  /** The open report this one would join, for the chosen category; undefined while asking. */
  let existing = $state.raw<ResultOf<typeof OPEN_PROBLEM_REPORT>["openProblemReport"] | undefined>(null);

  $effect(() => {
    const asked = category;
    if (!asked) { existing = null; return; }
    existing = undefined;
    let stale = false;
    request(OPEN_PROBLEM_REPORT, { work: target.work.id, category: asked }).then(
      (data) => { if (!stale) existing = data.openProblemReport; },
      () => { if (!stale) existing = null; },
    );
    return () => { stale = true; };
  });

  const captured = $derived(capturedLine(target.playback, [target.version, host.clientName]));
  const joining = $derived(!!existing);
  const close = () => { if (reportSheet.target === target) closeReport(); };

  async function submit() {
    if (!category || saving || existing === undefined) return;
    saving = true;
    const playback = target.playback ? {
      positionMs: target.playback.positionMs != null ? Math.round(target.playback.positionMs) : null,
      audio: target.playback.audio ?? null,
      subtitles: target.playback.subtitles ?? null,
      plan: target.playback.plan ?? null,
      reasons: (target.playback.reasons ?? []) as never[],
    } : null;
    try {
      const result = (await request(REPORT_PROBLEM, { input: { workId: target.work.id, editionId: target.editionId ?? null, mediaFileId: target.mediaFileId ?? null, category, description: description.trim() || null, playback } })).reportProblem;
      close();
      toast(result.joined ? "Added to the report. You’ll hear when it’s sorted." : "Reported. You’ll hear when an administrator looks at it.", "success");
    } catch (cause) {
      toast(cause instanceof Error ? cause.message : String(cause), "error");
    } finally {
      saving = false;
    }
  }
</script>

<Sheet title="Report a problem" subtitle={reportHeading(target.work)} {portalled} onDismiss={close}>
  {#if captured}
    <text {width} height={44} contain="width" maxLines={1} fontSize={22} color={color.text3} skipFocus>{captured}</text>
  {/if}
  <text {width} height={44} fontSize={type.caption} color={color.text2} skipFocus>What’s wrong?</text>
  {#each CATEGORIES as choice, index (choice.value)}
    <SettingsRow id={`report-${choice.value}`} kind="choice" {width} label={choice.label} detail={choice.hint} selected={category === choice.value}
      autofocus={index === 0} onPress={() => { category = choice.value; }} />
  {/each}
  {#if existing}
    <text {width} height={80} contain="width" maxLines={2} lineHeight={34} fontSize={type.caption} color={color.accent} skipFocus>
      {`${existing.mine || existing.following ? "You’ve reported this already. Add what you’re seeing now?" : "Someone already reported this. Add what you’re seeing?"}${existing.description && !existing.mine ? ` “${existing.description}”` : ""}`}
    </text>
  {/if}
  <SettingsRow id="report-description" {width} label={joining ? "What you’re seeing" : "Anything to add"} value={description || "Optional"} onPress={() => { typing = true; }} />
  <Row {width} height={80} gap={18} scroll="none">
    <Button id="report-submit" label={saving ? "Sending…" : joining ? "Add to report" : "Report"} primary height={76}
      disabled={!category || saving || existing === undefined} onPress={() => void submit()} />
    <Button id="report-cancel" label="Cancel" height={76} onPress={close} />
  </Row>
</Sheet>

{#if typing}
  <KeyboardSheet title={joining ? "What you’re seeing" : "Anything to add"} detail="When it happens, what you see" value={description} max={2000}
    onDone={(value) => { description = value; typing = false; }} onDismiss={() => { typing = false; }} />
{/if}
