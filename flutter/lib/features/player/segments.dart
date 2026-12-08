// SPDX-License-Identifier: AGPL-3.0-only
//
// What the player offers while an edition's recap, intro, credits or preview
// plays: to skip it, or to go on to what's next. Ported from
// `lib/ts/segments.ts`, which every client follows; change both together.

import '../../graphql/__generated__/schema.schema.gql.dart';

/// A stretch of an edition, as `Edition.segments` gives it.
class Span {
  const Span(this.kind, this.startMs, this.endMs, {this.source});

  final GSegmentKind kind;
  final int startMs;
  final int endMs;

  /// Who found it; a marker provider's (`REMOTE`) are credited.
  final GSegmentSource? source;
}

/// What to offer: skip [span], or play next because it runs to the end.
class SegmentOffer {
  const SegmentOffer.skip(this.span) : next = false;
  const SegmentOffer.next(this.span) : next = true;

  final Span span;
  final bool next;

  String get label => switch (span.kind) {
    GSegmentKind.RECAP => 'Skip recap',
    GSegmentKind.CREDITS => 'Skip credits',
    GSegmentKind.PREVIEW => 'Skip preview',
    _ => 'Skip intro',
  };
}

/// A segment's last moments aren't worth a button.
const skipLeadMs = 1500;

/// A segment ending this close to the end runs to it: past it is black or a
/// logo.
const _tailMs = 3000;

/// What to offer [atMs] into an edition [durationMs] long. Credits, or a
/// preview after them, that run to the end lead to the next episode, or to
/// nothing without one; credits a scene follows offer to skip to the scene.
SegmentOffer? offerAt(
  List<Span> spans,
  int atMs,
  int durationMs, {
  required bool hasNext,
}) {
  bool runsToEnd(Span s) => durationMs > 0 && s.endMs >= durationMs - _tailMs;
  final span =
      spans
          .where((s) => atMs >= s.startMs && atMs < s.endMs - skipLeadMs)
          .firstOrNull ??
      spans
          .where((s) => atMs >= s.startMs && atMs < s.endMs && runsToEnd(s))
          .firstOrNull;
  if (span == null) return null;
  final trailing =
      span.kind == GSegmentKind.CREDITS || span.kind == GSegmentKind.PREVIEW;
  if (trailing && runsToEnd(span)) {
    return hasNext ? SegmentOffer.next(span) : null;
  }
  return SegmentOffer.skip(span);
}

/// What a viewer has a player do as each kind of segment starts
/// (`PlaybackPreferences.skip`).
class SegmentSkip {
  const SegmentSkip({
    this.recap = GSkipMode.ASK,
    this.intro = GSkipMode.ASK,
    this.credits = GSkipMode.ASK,
    this.preview = GSkipMode.ASK,
  });

  final GSkipMode recap;
  final GSkipMode intro;
  final GSkipMode credits;
  final GSkipMode preview;

  GSkipMode of(GSegmentKind kind) => switch (kind) {
    GSegmentKind.RECAP => recap,
    GSegmentKind.CREDITS => credits,
    GSegmentKind.PREVIEW => preview,
    _ => intro,
  };

  SegmentSkip withMode(GSegmentKind kind, GSkipMode mode) => SegmentSkip(
    recap: kind == GSegmentKind.RECAP ? mode : recap,
    intro: kind == GSegmentKind.INTRO ? mode : intro,
    credits: kind == GSegmentKind.CREDITS ? mode : credits,
    preview: kind == GSegmentKind.PREVIEW ? mode : preview,
  );

  @override
  bool operator ==(Object other) =>
      other is SegmentSkip &&
      other.recap == recap &&
      other.intro == intro &&
      other.credits == credits &&
      other.preview == preview;

  @override
  int get hashCode => Object.hash(recap, intro, credits, preview);
}

/// What the server answers for a viewer who has set nothing.
const defaultSkip = SegmentSkip();

enum SkipAction {
  /// Skip it now.
  auto,

  /// Show its button.
  ask,
}

/// What to do with [offer] under the viewer's modes: skip it now, show its
/// button, or (null) show nothing. AUTO skips a segment once per playthrough:
/// a player remembers what it skipped (by its start) and asks again for one
/// seeked back into, which [skipped] says. Up Next offers (credits running to
/// the end) aren't skips, so they pass as [SkipAction.ask].
SkipAction? skipAction(
  SegmentOffer? offer,
  SegmentSkip? skip, {
  bool Function(Span span)? skipped,
}) {
  if (offer == null) return null;
  if (offer.next) return SkipAction.ask;
  final mode = (skip ?? defaultSkip).of(offer.span.kind);
  if (mode == GSkipMode.NEVER) return null;
  if (mode == GSkipMode.AUTO && !(skipped?.call(offer.span) ?? false)) {
    return SkipAction.auto;
  }
  return SkipAction.ask;
}
