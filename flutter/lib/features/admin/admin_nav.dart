// SPDX-License-Identifier: AGPL-3.0-only
//
// Administration's sections as a grouped list, the web's `AdminNav.svelte`:
// beside the open section when there's room, in a sheet on a phone. One
// highlight springs to the chosen row rather than each row lighting itself.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_press.dart';
import '../reports/reports.dart';
import '../setup/setup_guide.dart';
import 'admin_controller.dart';

class AdminNav extends StatefulWidget {
  const AdminNav({super.key, required this.controller, this.onPick});

  final AdminController controller;

  /// After a pick, for a sheet holding the list to close.
  final VoidCallback? onPick;

  @override
  State<AdminNav> createState() => _AdminNavState();
}

class _AdminNavState extends State<AdminNav> {
  final _stack = GlobalKey();
  final _rows = {
    for (final section in AdminSection.values) section: GlobalKey(),
  };

  /// Where the highlight sits: the chosen row's top and height in the list.
  final _mark = signal<(double, double)?>(null);

  /// Placed once without motion, so it doesn't fly in from the top.
  var _placed = false;

  void _measure(AdminSection selected) {
    if (!mounted) return;
    final stack = _stack.currentContext?.findRenderObject() as RenderBox?;
    final row =
        _rows[selected]?.currentContext?.findRenderObject() as RenderBox?;
    if (stack == null || row == null || !stack.hasSize || !row.hasSize) return;
    final top = row.localToGlobal(Offset.zero, ancestor: stack).dy;
    final next = (top, row.size.height);
    if (_mark.peek() != next) _mark.value = next;
  }

  void _pick(AdminSection section) {
    widget.controller.open(section);
    widget.onPick?.call();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final controller = widget.controller;
      final selected = controller.section.value;
      final data = controller.admin.data.value;
      final open = getIt<ReportsService>().openCount.value ?? 0;
      final remaining = getIt<SessionService>().setupProgress.value.remaining;
      // After layout, where the chosen row ended up; a resize moves it too.
      WidgetsBinding.instance.addPostFrameCallback((_) => _measure(selected));
      final still = MediaQuery.disableAnimationsOf(context);
      final mark = _mark.value;
      final animate = _placed && !still;
      if (mark != null) _placed = true;
      return Stack(
        key: _stack,
        children: [
          if (mark != null)
            AnimatedPositioned(
              left: 0,
              right: 0,
              top: mark.$1,
              height: mark.$2,
              duration: animate ? NfMotion.slow : Duration.zero,
              curve: NfMotion.spring,
              child: const DecoratedBox(
                decoration: BoxDecoration(
                  color: NfColors.surface3,
                  borderRadius: BorderRadius.all(Radius.circular(NfRadii.s)),
                ),
              ),
            ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, group) in AdminGroup.values.indexed) ...[
                if (index > 0) const SizedBox(height: 18),
                if (group.label case final label?)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(12, 0, 12, 6),
                    child: Text(label.toUpperCase(), style: NfType.eyebrow),
                  ),
                for (final section in group.sections)
                  Padding(
                    key: _rows[section],
                    padding: const EdgeInsets.only(bottom: 2),
                    child: _Row(
                      icon: section.icon,
                      label: section.label,
                      selected: section == selected,
                      trailing: switch (section) {
                        AdminSection.reports when open > 0 => NfBadge(
                          open,
                          label: '$open open',
                        ),
                        AdminSection.libraries => _quiet(
                          data?.libraries.length,
                        ),
                        AdminSection.users => _quiet(data?.users.length),
                        AdminSection.plugins => _quiet(data?.plugins.length),
                        _ => null,
                      },
                      onTap: () => _pick(section),
                    ),
                  ),
              ],
              const SizedBox(height: 14),
              const Divider(height: 1, color: NfColors.line),
              const SizedBox(height: 14),
              _Row(
                icon: PhosphorIconsRegular.compass,
                label: 'Setup guide',
                selected: false,
                trailing: remaining > 0
                    ? NfBadge(remaining, label: '$remaining steps left')
                    : null,
                onTap: () {
                  widget.onPick?.call();
                  unawaited(openSetupGuide());
                },
              ),
            ],
          ),
        ],
      );
    },
  );

  static Widget? _quiet(int? count) =>
      count == null || count == 0 ? null : NfBadge(count, quiet: true);
}

class _Row extends StatefulWidget {
  const _Row({
    required this.icon,
    required this.label,
    required this.selected,
    required this.onTap,
    this.trailing,
  });

  final IconData icon;
  final String label;
  final bool selected;
  final Widget? trailing;
  final VoidCallback onTap;

  @override
  State<_Row> createState() => _RowState();
}

class _RowState extends State<_Row> {
  final _hover = signal(false);

  @override
  Widget build(BuildContext context) {
    final selected = widget.selected;
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : NfMotion.base;
    return Semantics(
      button: true,
      selected: selected,
      label: widget.label,
      child: NfPressable(
        scale: 0.985,
        builder: (context, onPress) => Material(
          type: MaterialType.transparency,
          child: InkWell(
            borderRadius: BorderRadius.circular(NfRadii.s),
            hoverColor: Colors.transparent,
            onTap: widget.onTap,
            onHighlightChanged: onPress,
            onHover: (value) => _hover.value = value,
            child: SignalBuilder(
              builder: (context) {
                final hover = _hover.value && !selected;
                return AnimatedContainer(
                  duration: NfMotion.fast,
                  height: 38,
                  padding: const EdgeInsets.symmetric(horizontal: 12),
                  decoration: BoxDecoration(
                    // The chosen row's fill is the highlight beneath.
                    color: hover ? NfColors.surface : Colors.transparent,
                    borderRadius: BorderRadius.circular(NfRadii.s),
                  ),
                  child: Row(
                    children: [
                      TweenAnimationBuilder<Color?>(
                        tween: ColorTween(
                          end: selected
                              ? NfColors.accent
                              : hover
                              ? NfColors.text2
                              : NfColors.text3,
                        ),
                        duration: duration,
                        builder: (context, color, _) =>
                            Icon(widget.icon, size: 18, color: color),
                      ),
                      const SizedBox(width: 11),
                      Expanded(
                        child: AnimatedDefaultTextStyle(
                          duration: duration,
                          curve: NfMotion.easeOut,
                          style: nfText(
                            14,
                            weight: selected ? 600 : 550,
                            color: selected || hover
                                ? NfColors.text
                                : NfColors.text2,
                          ),
                          child: Text(
                            widget.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ),
                      if (widget.trailing case final trailing?) ...[
                        const SizedBox(width: 8),
                        trailing,
                      ],
                    ],
                  ),
                );
              },
            ),
          ),
        ),
      ),
    );
  }
}
