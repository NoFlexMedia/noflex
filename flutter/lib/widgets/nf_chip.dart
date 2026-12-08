// SPDX-License-Identifier: AGPL-3.0-only
//
// The app's one chip and count badge (DESIGN.md, Chips and badges). Nothing
// else draws a capsule label or a count: test/chips_test.dart fails on one
// built anywhere else.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../theme.dart';
import '../utils/status_chip.dart';
import 'nf_press.dart';

export '../utils/status_chip.dart' show ChipTone;

/// Compact for cards, rows and lists; regular for title pages, sheets and
/// filter rows.
enum NfChipSize { compact, regular }

/// Filled with the tone, or outlined for a quieter fact.
enum NfChipLook { fill, outline }

/// Square corners are for technical marks only: 4K, HDR10, a codec.
enum NfChipShape { pill, square }

/// A size's type, line, padding, icon and gap: the spec's table.
@immutable
class NfChipMetrics {
  const NfChipMetrics._(
    this.fontSize,
    this.line,
    this.padY,
    this.padX,
    this.icon,
    this.gap,
  );

  final double fontSize;
  final double line;
  final double padY;
  final double padX;
  final double icon;
  final double gap;

  static const border = 1.0;
  static const compact = NfChipMetrics._(11.5, 16, 3, 8, 12, 5);
  static const regular = NfChipMetrics._(13, 18, 6, 10, 14, 6);

  static NfChipMetrics of(NfChipSize size) =>
      size == NfChipSize.compact ? compact : regular;

  /// Line, padding and border: a chip's height, whatever it says.
  double get height => line + 2 * (padY + border);
}

({Color fill, Color ink}) _toneColors(ChipTone tone) => switch (tone) {
  ChipTone.neutral => (fill: NfColors.surface2, ink: NfColors.text2),
  ChipTone.progress => (fill: NfColors.accentSoft, ink: NfColors.accent),
  ChipTone.success => (fill: NfColors.successSoft, ink: NfColors.success),
  ChipTone.warning => (fill: NfColors.warningSoft, ink: NfColors.warning),
  ChipTone.danger => (fill: NfColors.dangerSoft, ink: NfColors.danger),
};

/// A status, a fact or a filter. Its width is its content's, with the same
/// padding on both sides; it never wraps, and a label too long for its row
/// ends in an ellipsis while [fullLabel] (or [label]) stays its semantic
/// label.
///
/// With [onTap] it's a filter (pass [selected] for one that toggles); with
/// [onRemove] it ends in ✕ and removes itself. Otherwise it's static, except
/// that a toggle ([selected] set) without [onTap] is a disabled filter.
class NfChip extends StatefulWidget {
  const NfChip(
    this.label, {
    super.key,
    this.fullLabel,
    this.detail,
    this.size = NfChipSize.compact,
    this.tone = ChipTone.neutral,
    this.look = NfChipLook.fill,
    this.shape = NfChipShape.pill,
    this.solid = false,
    this.mono = false,
    this.icon,
    this.leading,
    this.progress,
    this.onTap,
    this.onRemove,
    this.selected,
    this.enabled = true,
    this.live = false,
  });

  final String label;

  /// The whole label when [label] is a short form, for assistive tech.
  final String? fullLabel;

  /// Quieter text after the label: a size, a count.
  final String? detail;
  final NfChipSize size;
  final ChipTone tone;
  final NfChipLook look;
  final NfChipShape shape;

  /// Over artwork: the scrim carries the label, the icon keeps the tone.
  final bool solid;

  /// Paths, hooks and other identifiers.
  final bool mono;
  final IconData? icon;

  /// In place of [icon], for what isn't one: a spinner, an avatar.
  final Widget? leading;

  /// A download's progress, 0–1, as a meter along the foot.
  final double? progress;
  final VoidCallback? onTap;
  final VoidCallback? onRemove;
  final bool? selected;
  final bool enabled;

  /// Announce changes, for a status that moves on by itself.
  final bool live;

  /// How wide a chip of just [label] is, to lay a row of them out before
  /// building it.
  static double widthOf(
    BuildContext context,
    String label, {
    NfChipSize size = NfChipSize.compact,
  }) {
    final metrics = NfChipMetrics.of(size);
    final painter = TextPainter(
      text: TextSpan(text: label, style: _labelStyle(metrics, NfColors.text)),
      maxLines: 1,
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
    )..layout();
    final width =
        painter.width.ceilToDouble() +
        2 * (metrics.padX + NfChipMetrics.border);
    painter.dispose();
    return width;
  }

  static TextStyle _labelStyle(
    NfChipMetrics metrics,
    Color color, {
    bool mono = false,
    bool square = false,
  }) =>
      (mono
              ? NfType.mono.copyWith(fontSize: metrics.fontSize, color: color)
              : nfText(
                  metrics.fontSize,
                  weight: square ? 700 : 600,
                  color: color,
                  letterSpacing: square ? 0.4 : 0,
                  features: NfType.tabular,
                ))
          .copyWith(
            height: metrics.line / metrics.fontSize,
            leadingDistribution: TextLeadingDistribution.even,
          );

  @override
  State<NfChip> createState() => _NfChipState();
}

class _NfChipState extends State<NfChip> {
  final _press = Press();
  final _focused = signal(false);

  @override
  void dispose() {
    _press.dispose();
    _focused.dispose();
    super.dispose();
  }

  bool get _interactive =>
      widget.onTap != null ||
      widget.onRemove != null ||
      widget.selected != null;

  bool get _enabled =>
      widget.enabled && (widget.onTap != null || widget.onRemove != null);

  @override
  Widget build(BuildContext context) {
    final metrics = NfChipMetrics.of(widget.size);
    final tone = _toneColors(widget.tone);
    final selected = widget.selected ?? false;
    final interactive = _interactive;
    final radius = BorderRadius.circular(
      widget.shape == NfChipShape.square ? NfRadii.xs : NfRadii.pill,
    );

    var fill = tone.fill;
    var ink = tone.ink;
    var mark = tone.ink;
    var border = Colors.transparent;
    if (widget.look == NfChipLook.outline) {
      fill = Colors.transparent;
      border = NfColors.lineStrong;
    }
    if (interactive &&
        (widget.look == NfChipLook.outline ||
            widget.tone == ChipTone.neutral)) {
      fill = Colors.transparent;
      border = NfColors.line;
    }
    if (selected) {
      fill = NfColors.accentSoft;
      border = const Color(0x66D4FF5A);
      ink = NfColors.text;
      mark = NfColors.accent;
    }
    if (widget.solid) {
      fill = const Color(0xC707080B);
      ink = NfColors.text;
    }

    final style = NfChip._labelStyle(
      metrics,
      ink,
      mono: widget.mono,
      square: widget.shape == NfChipShape.square,
    );
    final leading =
        widget.leading ??
        (widget.icon == null ? null : Icon(widget.icon, size: metrics.icon));
    Widget body = Padding(
      padding: EdgeInsets.symmetric(
        horizontal: metrics.padX,
        vertical: metrics.padY,
      ),
      child: IconTheme.merge(
        data: IconThemeData(size: metrics.icon, color: mark),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (leading != null) ...[leading, SizedBox(width: metrics.gap)],
            Flexible(
              child: Text(
                widget.label,
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.ellipsis,
                style: style,
              ),
            ),
            if (widget.detail != null) ...[
              SizedBox(width: metrics.gap),
              Text(
                widget.detail!,
                maxLines: 1,
                style: style.copyWith(
                  color: NfColors.text3,
                  fontVariations: const [FontVariation('wght', 500)],
                ),
              ),
            ],
            if (widget.onRemove != null) ...[
              SizedBox(width: metrics.gap),
              Icon(PhosphorIconsBold.x, size: metrics.icon),
            ],
          ],
        ),
      ),
    );

    final progress = widget.progress;
    Widget chip = DecoratedBox(
      decoration: BoxDecoration(
        color: fill,
        borderRadius: radius,
        border: Border.all(color: border, width: NfChipMetrics.border),
      ),
      child: ClipRRect(
        borderRadius: radius,
        child: Stack(
          children: [
            Padding(
              padding: const EdgeInsets.all(NfChipMetrics.border),
              child: body,
            ),
            if (progress != null)
              Positioned(
                left: 0,
                right: 0,
                bottom: 0,
                child: TweenAnimationBuilder<double>(
                  tween: Tween(end: progress.clamp(0.0, 1.0)),
                  duration: MediaQuery.disableAnimationsOf(context)
                      ? Duration.zero
                      : NfMotion.slow,
                  curve: NfMotion.easeOut,
                  builder: (_, value, _) => LinearProgressIndicator(
                    value: value,
                    minHeight: 2,
                    color: NfColors.accent,
                    backgroundColor: const Color(0x1FFFFFFF),
                  ),
                ),
              ),
          ],
        ),
      ),
    );

    if (interactive) {
      final inked = Material(
        type: MaterialType.transparency,
        child: InkWell(
          onTap: _enabled ? (widget.onRemove ?? widget.onTap) : null,
          onHighlightChanged: _press.update,
          onFocusChange: (focused) => _focused.value = focused,
          customBorder: RoundedRectangleBorder(borderRadius: radius),
          focusColor: Colors.transparent,
          child: chip,
        ),
      );
      // The ring sits outside the chip and takes no space.
      final ringed = SignalBuilder(
        builder: (_) => Stack(
          clipBehavior: Clip.none,
          children: [
            inked,
            if (_focused.value)
              Positioned(
                left: -3,
                top: -3,
                right: -3,
                bottom: -3,
                child: IgnorePointer(
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      borderRadius: radius.add(BorderRadius.circular(3)),
                      border: Border.all(color: NfColors.focus, width: 2),
                    ),
                  ),
                ),
              ),
          ],
        ),
      );
      chip = NfSink(
        press: _press,
        scale: NfMotion.pressScaleSmall,
        child: ringed,
      );
      if (!_enabled) chip = Opacity(opacity: 0.45, child: chip);
    }

    final name = widget.fullLabel ?? widget.label;
    // Shrink-wrapped even when a parent hands down a tight width (a
    // Positioned across a card), so the padding stays the same on both sides.
    return Align(
      alignment: AlignmentDirectional.centerStart,
      widthFactor: 1,
      heightFactor: 1,
      child: Semantics(
        container: true,
        label: widget.onRemove != null ? 'Remove $name' : name,
        value: widget.detail,
        button: interactive,
        enabled: interactive ? _enabled : null,
        selected: widget.selected,
        liveRegion: widget.live,
        excludeSemantics: true,
        child: chip,
      ),
    );
  }
}

/// Where a request or a problem report is, in the words every client uses
/// (`utils/status_chip.dart`). Compact shows the short label, with the full
/// one as its semantic label; [solid] sits over artwork.
class NfStatusChip extends StatelessWidget {
  const NfStatusChip(
    this.chip, {
    super.key,
    this.size = NfChipSize.compact,
    this.solid = false,
  });

  /// A request by its status's name, and a download's progress.
  NfStatusChip.request(
    String status, {
    Key? key,
    double? progress,
    NfChipSize size = NfChipSize.compact,
    bool solid = false,
  }) : this(
         requestChip(status, progress: progress),
         key: key,
         size: size,
         solid: solid,
       );

  /// A problem report by its status's name.
  NfStatusChip.report(
    String status, {
    Key? key,
    NfChipSize size = NfChipSize.compact,
  }) : this(reportChip(status), key: key, size: size);

  final StatusChipData chip;
  final NfChipSize size;
  final bool solid;

  @override
  Widget build(BuildContext context) => NfChip(
    size == NfChipSize.compact ? chip.short : chip.label,
    fullLabel: chip.label,
    tone: chip.tone,
    icon: chip.iconData,
    progress: chip.progress,
    size: size,
    solid: solid,
    live: true,
  );
}

/// A count: the bell's unread, a tab's waiting items. One digit is a circle;
/// 100 and up read "99+". [label] names what's counted for assistive tech
/// ("3 unread").
class NfBadge extends StatelessWidget {
  const NfBadge(this.count, {super.key, this.label, this.quiet = false});

  final int count;
  final String? label;

  /// A total beside a label rather than something waiting on the viewer,
  /// which is what the accent is for.
  final bool quiet;

  static const _line = 14.0;
  static const _padY = 2.0;

  @override
  Widget build(BuildContext context) {
    final shown = count > 99 ? '99+' : '$count';
    return Semantics(
      label: label ?? shown,
      excludeSemantics: true,
      child: Container(
        constraints: const BoxConstraints(minWidth: _line + 2 * _padY),
        padding: const EdgeInsets.symmetric(horizontal: 5, vertical: _padY),
        decoration: BoxDecoration(
          color: quiet ? NfColors.surface3 : NfColors.accent,
          borderRadius: BorderRadius.circular(NfRadii.pill),
        ),
        child: Text(
          shown,
          textAlign: TextAlign.center,
          maxLines: 1,
          style:
              nfText(
                10.5,
                weight: 750,
                color: quiet ? NfColors.text2 : NfColors.accentInk,
                letterSpacing: 0,
                features: NfType.tabular,
              ).copyWith(
                height: _line / 10.5,
                leadingDistribution: TextLeadingDistribution.even,
              ),
        ),
      ),
    );
  }
}
