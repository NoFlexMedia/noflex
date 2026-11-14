// SPDX-License-Identifier: AGPL-3.0-only
//
// What the player offers while an edition's recap, intro, credits or preview
// plays: to skip it, or to go on to what's next. Ported from
// `lib/ts/segments.ts`, which every client follows; change both together.

import '../../graphql/__generated__/schema.schema.gql.dart';

/// A stretch of an edition, as `Edition.segments` gives it.
class Span {
  const Span(this.kind, this.startMs, this.endMs);

  final GSegmentKind kind;
  final int startMs;
  final int endMs;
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

/// Recaps and intros are skipped by themselves where a viewer asks; credits
/// and previews never are.
bool autoSkips(GSegmentKind kind) =>
    kind == GSegmentKind.RECAP || kind == GSegmentKind.INTRO;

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
