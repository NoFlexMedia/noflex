// SPDX-License-Identifier: AGPL-3.0-only
//
// What the setup guide's steps are built from, as the web's `Step.svelte`,
// `Learn.svelte` and `setup.css`: a step's page, its "how this works" folds,
// cards and statuses, and the flow diagrams in its lessons.

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../theme.dart';
import '../../widgets/nf_press.dart';

/// The step heading's size: large on a wide window, smaller on a phone.
TextStyle stepTitleStyle(BuildContext context, {bool hero = false}) {
  final wide = MediaQuery.sizeOf(context).width >= 720;
  final size = hero ? (wide ? 56.0 : 38.0) : (wide ? 40.0 : 30.0);
  return nfText(
    size,
    weight: hero ? 720 : 700,
    letterSpacing: -size * (hero ? 0.05 : 0.04),
    height: 1.05,
  );
}

/// At most [width] wide, from the start of a column that stretches its
/// children: reading width for text, a card that would sprawl.
class Measure extends StatelessWidget {
  const Measure({super.key, required this.width, required this.child});
  final double width;
  final Widget child;

  @override
  Widget build(BuildContext context) => Align(
    alignment: AlignmentDirectional.topStart,
    child: ConstrainedBox(
      constraints: BoxConstraints(maxWidth: width),
      child: child,
    ),
  );
}

/// Fades up a short rise after [delay], once, as it mounts.
class FadeUp extends StatefulWidget {
  const FadeUp({super.key, required this.child, this.delay = Duration.zero});
  final Widget child;
  final Duration delay;

  @override
  State<FadeUp> createState() => _FadeUpState();
}

class _FadeUpState extends State<FadeUp> with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: widget.delay + NfMotion.slow,
  );
  late final _curve = CurvedAnimation(
    parent: _controller,
    curve: Interval(
      widget.delay.inMicroseconds /
          (widget.delay + NfMotion.slow).inMicroseconds,
      1,
      curve: NfMotion.easeOut,
    ),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_controller.isAnimating || _controller.isCompleted) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      _controller.value = 1;
    } else {
      unawaited(_controller.forward());
    }
  }

  @override
  void dispose() {
    _curve.dispose();
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FadeTransition(
    opacity: _curve,
    child: AnimatedBuilder(
      animation: _curve,
      builder: (context, child) => Transform.translate(
        offset: Offset(0, NfMotion.rise * (1 - _curve.value)),
        child: child,
      ),
      child: widget.child,
    ),
  );
}

/// The delay of the [index]th piece of a step rolling in under its heading.
Duration stepDelay(int index) =>
    Duration(milliseconds: 90 + 60 * math.min(index, 4));

/// One step's page: what it's about, then its pieces rolling in beneath.
/// [wide] lets the body run past reading width, for grids of cards.
class StepPage extends StatelessWidget {
  const StepPage({
    super.key,
    required this.title,
    required this.children,
    this.eyebrow,
    this.lead,
    this.wide = false,
  });

  final String? eyebrow;
  final String title;
  final String? lead;
  final bool wide;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.topLeft,
    child: ConstrainedBox(
      constraints: BoxConstraints(maxWidth: wide ? 980 : 760),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (eyebrow != null) ...[
            Text(eyebrow!.toUpperCase(), style: NfType.eyebrow),
            const SizedBox(height: 12),
          ],
          Text(title, style: stepTitleStyle(context)),
          if (lead != null) ...[
            const SizedBox(height: 12),
            Measure(
              width: 640,
              child: Text(
                lead!,
                style: nfText(16, color: NfColors.text2, height: 1.6),
              ),
            ),
          ],
          const SizedBox(height: 28),
          for (final (index, child) in children.indexed) ...[
            if (index > 0) const SizedBox(height: 18),
            FadeUp(delay: stepDelay(index), child: child),
          ],
        ],
      ),
    ),
  );
}

enum STone { none, good, attention }

enum SIconTone { plain, on, ok, warn }

/// A square glyph leading a card or a row.
class SIcon extends StatelessWidget {
  const SIcon(
    this.icon, {
    super.key,
    this.tone = SIconTone.plain,
    this.size = 40,
  });
  final IconData icon;
  final SIconTone tone;
  final double size;

  @override
  Widget build(BuildContext context) {
    final (background, color) = switch (tone) {
      SIconTone.plain => (NfColors.surface2, NfColors.text2),
      SIconTone.on => (NfColors.accentSoft, NfColors.accent),
      SIconTone.ok => (NfColors.successSoft, NfColors.success),
      SIconTone.warn => (NfColors.warningSoft, NfColors.warning),
    };
    return AnimatedContainer(
      duration: NfMotion.base,
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: background,
        borderRadius: BorderRadius.circular(size * 0.3),
      ),
      child: Icon(icon, size: size / 2, color: color),
    );
  }
}

/// A card of the guide's: a border that turns green when something is ready
/// and amber when it wants attention.
class SCard extends StatelessWidget {
  const SCard({
    super.key,
    required this.child,
    this.tone = STone.none,
    this.padding = const EdgeInsets.all(18),
    this.onTap,
  });

  final Widget child;
  final STone tone;
  final EdgeInsets padding;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final border = switch (tone) {
      STone.none => NfColors.line,
      STone.good => const Color(0x476EE7A8),
      STone.attention => const Color(0x4DFFC164),
    };
    final shape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(NfRadii.l),
      side: BorderSide(color: border),
    );
    if (onTap == null) {
      return AnimatedContainer(
        duration: NfMotion.base,
        padding: padding,
        decoration: ShapeDecoration(color: NfColors.surface, shape: shape),
        child: child,
      );
    }
    return _LiftCard(
      shape: shape,
      padding: padding,
      onTap: onTap!,
      child: child,
    );
  }
}

/// A card that's a link: lifts under a pointer, sinks when pressed, and its
/// trailing arrow leans the way it goes.
class _LiftCard extends StatefulWidget {
  const _LiftCard({
    required this.shape,
    required this.padding,
    required this.onTap,
    required this.child,
  });

  final ShapeBorder shape;
  final EdgeInsets padding;
  final VoidCallback onTap;
  final Widget child;

  @override
  State<_LiftCard> createState() => _LiftCardState();
}

class _LiftCardState extends State<_LiftCard> {
  final _hover = signal(false);

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return SignalBuilder(
      builder: (context) => AnimatedSlide(
        offset: Offset(0, _hover.value ? -0.02 : 0),
        duration: still ? Duration.zero : NfMotion.pressUp,
        curve: NfMotion.spring,
        child: NfPressable(
          builder: (context, onPress) => Material(
            color: _hover.value ? NfColors.surface2 : NfColors.surface,
            shape: widget.shape,
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onTap: widget.onTap,
              onHover: (value) => _hover.value = value,
              onHighlightChanged: onPress,
              child: Padding(padding: widget.padding, child: widget.child),
            ),
          ),
        ),
      ),
    );
  }
}

/// A card's head: its glyph, title and what it's for, and anything after.
class SCardHead extends StatelessWidget {
  const SCardHead({
    super.key,
    required this.title,
    this.icon,
    this.glyph,
    this.tone = SIconTone.plain,
    this.subtitle,
    this.trailing,
  });

  final IconData? icon;

  /// In the glyph's place: a provider's logo.
  final Widget? glyph;
  final SIconTone tone;
  final String title;
  final String? subtitle;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      if (glyph != null) glyph! else if (icon != null) SIcon(icon!, tone: tone),
      const SizedBox(width: 12),
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 2,
          children: [
            Text(title, style: nfText(16, weight: 650)),
            if (subtitle != null)
              Text(subtitle!, style: NfType.caption.copyWith(fontSize: 13)),
          ],
        ),
      ),
      ?trailing,
    ],
  );
}

/// A card's body text.
class SText extends StatelessWidget {
  const SText(this.text, {super.key});
  final String text;

  @override
  Widget build(BuildContext context) =>
      Text(text, style: nfText(13.5, color: NfColors.text3, height: 1.5));
}

enum SStatusTone { plain, ok, warn, bad, busy }

/// Where something stands, in its tone, with an icon or a spinner.
class SStatus extends StatelessWidget {
  const SStatus(
    this.text, {
    super.key,
    this.tone = SStatusTone.plain,
    this.icon,
  });

  final String text;
  final SStatusTone tone;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    final color = switch (tone) {
      SStatusTone.plain => NfColors.text2,
      SStatusTone.ok => NfColors.success,
      SStatusTone.warn => NfColors.warning,
      SStatusTone.bad => NfColors.danger,
      SStatusTone.busy => NfColors.accent,
    };
    return Semantics(
      liveRegion: tone == SStatusTone.busy,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(top: 1),
            child: tone == SStatusTone.busy && icon == null
                ? SizedBox.square(
                    dimension: 14,
                    child: CircularProgressIndicator(
                      strokeWidth: 1.8,
                      color: color,
                    ),
                  )
                : Icon(
                    icon ??
                        switch (tone) {
                          SStatusTone.ok => PhosphorIconsFill.checkCircle,
                          SStatusTone.warn ||
                          SStatusTone.bad => PhosphorIconsRegular.warningCircle,
                          _ => PhosphorIconsRegular.info,
                        },
                    size: 15,
                    color: color,
                  ),
          ),
          const SizedBox(width: 7),
          Flexible(
            child: Text(text, style: nfText(13.5, weight: 550, color: color)),
          ),
        ],
      ),
    );
  }
}

/// A note in the flow of a step: something to know, or ([warn]) to act on.
class SNote extends StatelessWidget {
  const SNote(this.text, {super.key, this.icon, this.warn = false});
  final String text;
  final IconData? icon;
  final bool warn;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
    decoration: BoxDecoration(
      color: warn ? NfColors.warningSoft : NfColors.surface2,
      borderRadius: BorderRadius.circular(NfRadii.m),
    ),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.only(top: 2),
          child: Icon(
            icon ?? PhosphorIconsRegular.info,
            size: 16,
            color: warn ? NfColors.warning : NfColors.text2,
          ),
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Text(
            text,
            style: nfText(13.5, color: NfColors.text2, height: 1.55),
          ),
        ),
      ],
    ),
  );
}

/// A titled group within a step.
class SSection extends StatelessWidget {
  const SSection({
    super.key,
    required this.title,
    required this.child,
    this.body,
  });

  final String title;
  final String? body;
  final Widget child;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(title, style: nfText(17, weight: 650, letterSpacing: -0.2)),
      if (body != null) ...[
        const SizedBox(height: 6),
        Measure(
          width: 640,
          child: Text(
            body!,
            style: nfText(14, color: NfColors.text3, height: 1.55),
          ),
        ),
      ],
      const SizedBox(height: 12),
      child,
    ],
  );
}

/// Quieter text in the flow of a step: where something else lives.
class SSub extends StatelessWidget {
  const SSub(this.text, {super.key, this.icon});
  final String text;
  final IconData? icon;

  @override
  Widget build(BuildContext context) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      if (icon != null) ...[
        Padding(
          padding: const EdgeInsets.only(top: 2),
          child: Icon(icon, size: 14, color: NfColors.text3),
        ),
        const SizedBox(width: 8),
      ],
      Expanded(
        child: Text(text, style: nfText(13.5, color: NfColors.text3)),
      ),
    ],
  );
}

/// Cards in as many columns as fit at [minWidth], each row as tall as its
/// tallest card.
class SGrid extends StatelessWidget {
  const SGrid({
    super.key,
    required this.children,
    this.minWidth = 260,
    this.gap = 12,
    this.stagger = false,
    this.fit = false,
  });

  final List<Widget> children;
  final double minWidth;

  /// No empty columns: a few cards share the whole width between them.
  final bool fit;
  final double gap;

  /// Each card rolls in a step after the one before.
  final bool stagger;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      var count = math.max(
        1,
        ((constraints.maxWidth + gap) / (minWidth + gap)).floor(),
      );
      if (fit) count = math.min(count, math.max(1, children.length));
      final rows = <Widget>[];
      for (var start = 0; start < children.length; start += count) {
        final end = math.min(start + count, children.length);
        rows.add(
          IntrinsicHeight(
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (var i = start; i < start + count; i++) ...[
                  if (i > start) SizedBox(width: gap),
                  Expanded(
                    child: i < end
                        ? (stagger
                              ? FadeUp(
                                  delay:
                                      NfMotion.staggerStep *
                                      2 *
                                      math.min(i, NfMotion.staggerCap),
                                  child: children[i],
                                )
                              : children[i])
                        : const SizedBox(),
                  ),
                ],
              ],
            ),
          ),
        );
      }
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: gap,
        children: rows,
      );
    },
  );
}

/// An on-or-off setting as a card, the whole of it a target.
class SToggle extends StatelessWidget {
  const SToggle({
    super.key,
    required this.title,
    required this.value,
    required this.onChanged,
    this.detail,
    this.icon,
  });

  final String title;
  final String? detail;
  final IconData? icon;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) => Material(
    color: value ? const Color(0x0AD4FF5A) : NfColors.surface,
    shape: RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(NfRadii.m),
      side: const BorderSide(color: NfColors.line),
    ),
    clipBehavior: Clip.antiAlias,
    child: InkWell(
      onTap: onChanged == null ? null : () => onChanged!(!value),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 3,
                children: [
                  Row(
                    children: [
                      if (icon != null) ...[
                        Icon(icon, size: 15, color: NfColors.text),
                        const SizedBox(width: 6),
                      ],
                      Flexible(
                        child: Text(title, style: nfText(15, weight: 600)),
                      ),
                    ],
                  ),
                  if (detail != null)
                    Text(
                      detail!,
                      style: nfText(13, color: NfColors.text3, height: 1.45),
                    ),
                ],
              ),
            ),
            const SizedBox(width: 14),
            Switch(value: value, onChanged: onChanged),
          ],
        ),
      ),
    ),
  );
}

/// A step's "how this works": closed by default, so the lesson is there for
/// whoever wants it and never stands between anyone and the choice. [figure]
/// is drawn above the text. With [controls] it's a "more options" fold
/// instead: settings most people leave alone, laid out full width.
class Learn extends StatefulWidget {
  const Learn({
    super.key,
    required this.title,
    required this.children,
    this.icon = PhosphorIconsRegular.lightbulb,
    this.openIcon = PhosphorIconsFill.lightbulb,
    this.figure,
    this.controls = false,
  });

  final String title;
  final IconData icon;

  /// The glyph while open: the filled weight of [icon].
  final IconData openIcon;
  final Widget? figure;
  final bool controls;
  final List<Widget> children;

  @override
  State<Learn> createState() => _LearnState();
}

class _LearnState extends State<Learn> with SingleTickerProviderStateMixin {
  final _open = signal(false);
  late final _controller = AnimationController(
    vsync: this,
    duration: NfMotion.slow,
    reverseDuration: NfMotion.base,
  );
  late final _size = CurvedAnimation(
    parent: _controller,
    curve: NfMotion.easeOut,
    reverseCurve: const FlippedCurve(NfMotion.easeOut),
  );
  // The content fades in a beat after the fold starts opening.
  late final _fade = CurvedAnimation(
    parent: _controller,
    curve: const Interval(0.15, 0.7, curve: NfMotion.easeOut),
  );

  @override
  void dispose() {
    _size.dispose();
    _fade.dispose();
    _controller.dispose();
    super.dispose();
  }

  void _toggle() {
    final open = !_open.value;
    _open.value = open;
    if (MediaQuery.disableAnimationsOf(context)) {
      _controller.value = open ? 1 : 0;
    } else if (open) {
      unawaited(_controller.forward());
    } else {
      unawaited(_controller.reverse());
    }
  }

  @override
  Widget build(BuildContext context) {
    final narrow = MediaQuery.sizeOf(context).width < 560;
    return SignalBuilder(
      builder: (context) {
        final open = _open.value;
        return AnimatedContainer(
          duration: NfMotion.base,
          decoration: BoxDecoration(
            color: open ? const Color(0x0BFFFFFF) : NfColors.surface,
            borderRadius: BorderRadius.circular(NfRadii.m),
            border: Border.all(
              color: open ? NfColors.lineStrong : NfColors.line,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Semantics(
                button: true,
                expanded: open,
                child: InkWell(
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  onTap: _toggle,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                    child: Row(
                      children: [
                        AnimatedContainer(
                          duration: NfMotion.base,
                          width: 26,
                          height: 26,
                          decoration: BoxDecoration(
                            color: open
                                ? NfColors.accentSoft
                                : NfColors.surface2,
                            borderRadius: BorderRadius.circular(8),
                          ),
                          child: Icon(
                            open ? widget.openIcon : widget.icon,
                            size: 15,
                            color: open ? NfColors.accent : NfColors.text2,
                          ),
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Text(
                            widget.title,
                            style: nfText(
                              14,
                              weight: 600,
                              color: open ? NfColors.text : NfColors.text2,
                            ),
                          ),
                        ),
                        AnimatedRotation(
                          turns: open ? 0.5 : 0,
                          duration: NfMotion.base,
                          curve: NfMotion.easeOut,
                          child: const Icon(
                            PhosphorIconsRegular.caretDown,
                            size: 14,
                            color: NfColors.text2,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              SizeTransition(
                sizeFactor: _size,
                alignment: Alignment.topCenter,
                child: FadeTransition(
                  opacity: _fade,
                  child: ExcludeFocus(excluding: !open, child: _body(narrow)),
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _body(bool narrow) {
    final inset = widget.controls || narrow ? 16.0 : 50.0;
    return Padding(
      padding: EdgeInsets.fromLTRB(14, 4, 14, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (widget.figure != null) ...[
            widget.figure!,
            const SizedBox(height: 10),
          ],
          Padding(
            padding: EdgeInsets.only(left: inset - 14, right: 2),
            child: DefaultTextStyle(
              style: widget.controls
                  ? nfText(14, height: 1.45)
                  : nfText(14, color: NfColors.text2, height: 1.6),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: widget.controls ? 16 : 8,
                children: widget.children,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// A paragraph of a lesson, with **bold** runs in the text colour.
class LearnText extends StatelessWidget {
  const LearnText(this.text, {super.key});
  final String text;

  @override
  Widget build(BuildContext context) {
    final base = DefaultTextStyle.of(context).style;
    final parts = text.split('**');
    return Text.rich(
      TextSpan(
        children: [
          for (final (index, part) in parts.indexed)
            TextSpan(
              text: part,
              style: index.isOdd
                  ? base.merge(nfText(14, weight: 600, color: NfColors.text))
                  : null,
            ),
        ],
      ),
      style: base,
    );
  }
}

/// One box of a [FlowDiagram].
class FlowNode {
  const FlowNode({
    required this.title,
    this.icon,
    this.glyph,
    this.detail,
    this.lit = false,
  });
  final IconData? icon;

  /// In the icon's place: the brand mark, a row of icons.
  final Widget? glyph;
  final String title;
  final String? detail;
  final bool lit;
}

/// Boxes joined by lines a dot travels along, one line after another, for the
/// guide's lessons. Scrolls sideways where it can't fit.
class FlowDiagram extends StatefulWidget {
  const FlowDiagram({super.key, required this.nodes, this.feeder});
  final List<FlowNode> nodes;

  /// A box feeding the middle one from below, its line climbing into it.
  final FlowNode? feeder;

  @override
  State<FlowDiagram> createState() => _FlowDiagramState();
}

class _FlowDiagramState extends State<FlowDiagram>
    with SingleTickerProviderStateMixin {
  static const _lap = Duration(milliseconds: 2400);
  late final _controller = AnimationController(vsync: this, duration: _lap);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (MediaQuery.disableAnimationsOf(context)) {
      _controller.stop();
    } else if (!_controller.isAnimating) {
      unawaited(_controller.repeat());
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final nodes = widget.nodes;
    final row = IntrinsicHeight(
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (index, node) in nodes.indexed) ...[
            if (index > 0)
              Expanded(
                child: _Link(
                  progress: _controller,
                  // Each line starts its dot a beat after the one before.
                  offset: (index - 1) * 0.25,
                  still: still,
                ),
              ),
            _Box(node),
          ],
        ],
      ),
    );
    final feeder = widget.feeder;
    return LayoutBuilder(
      builder: (context, constraints) {
        // Boxes at their narrowest with short lines between, or it scrolls.
        final fits =
            constraints.maxWidth >= nodes.length * 84 + (nodes.length - 1) * 20;
        final diagram = Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox(
              width: fits ? constraints.maxWidth : nodes.length * 150,
              child: row,
            ),
            if (feeder != null) ...[
              SizedBox(
                height: 26,
                width: 2,
                child: _Link(
                  progress: _controller,
                  offset: 0.5,
                  still: still,
                  vertical: true,
                ),
              ),
              _Box(feeder),
            ],
          ],
        );
        return Padding(
          padding: const EdgeInsets.only(top: 6, bottom: 2),
          child: fits
              ? diagram
              : SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: diagram,
                ),
        );
      },
    );
  }
}

class _Box extends StatelessWidget {
  const _Box(this.node);
  final FlowNode node;

  @override
  Widget build(BuildContext context) {
    final ink = node.lit ? NfColors.accent : NfColors.text2;
    return Container(
      constraints: const BoxConstraints(minWidth: 84, maxWidth: 150),
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 10),
      decoration: BoxDecoration(
        color: node.lit ? NfColors.accentSoft : NfColors.surface2,
        borderRadius: BorderRadius.circular(NfRadii.m),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        spacing: 5,
        children: [
          if (node.glyph != null)
            node.glyph!
          else if (node.icon != null)
            Icon(node.icon, size: 18, color: ink),
          Text(
            node.title,
            textAlign: TextAlign.center,
            style: nfText(
              12.5,
              weight: 600,
              color: node.lit ? NfColors.accent : NfColors.text,
              height: 1.25,
            ),
          ),
          if (node.detail != null)
            Text(
              node.detail!,
              textAlign: TextAlign.center,
              style: nfText(11.5, color: ink, height: 1.3),
            ),
        ],
      ),
    );
  }
}

/// A line between two boxes, a dot running along it once a lap.
class _Link extends StatelessWidget {
  const _Link({
    required this.progress,
    required this.offset,
    required this.still,
    this.vertical = false,
  });

  final Animation<double> progress;
  final double offset;
  final bool still;
  final bool vertical;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: vertical
        ? const BoxConstraints()
        : const BoxConstraints(minWidth: 20),
    child: CustomPaint(
      painter: _LinkPainter(
        progress: progress,
        offset: offset,
        still: still,
        vertical: vertical,
      ),
    ),
  );
}

class _LinkPainter extends CustomPainter {
  _LinkPainter({
    required this.progress,
    required this.offset,
    required this.still,
    required this.vertical,
  }) : super(repaint: progress);

  final Animation<double> progress;
  final double offset;
  final bool still;
  final bool vertical;

  @override
  void paint(Canvas canvas, Size size) {
    final line = Paint()
      ..color = NfColors.lineStrong
      ..strokeWidth = 1.5;
    final (from, to) = vertical
        ? (Offset(size.width / 2, size.height), Offset(size.width / 2, 0))
        : (Offset(0, size.height / 2), Offset(size.width, size.height / 2));
    canvas.drawLine(from, to, line);
    // As the web's `travel`: fades in over the first 15%, out over the last.
    final t = still ? 0.5 : (progress.value - offset) % 1;
    final opacity = still
        ? 1.0
        : t < 0.15
        ? t / 0.15
        : t > 0.85
        ? (1 - t) / 0.15
        : 1.0;
    final eased = still ? 0.5 : NfMotion.easeInOut.transform(t);
    final dot = Offset.lerp(from, to, eased)!;
    canvas.drawCircle(
      dot,
      3,
      Paint()..color = NfColors.accent.withValues(alpha: opacity),
    );
  }

  @override
  bool shouldRepaint(_LinkPainter old) =>
      old.offset != offset || old.still != still || old.vertical != vertical;
}
