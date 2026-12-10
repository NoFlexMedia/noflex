// SPDX-License-Identifier: AGPL-3.0-only
//
// Toasts, confirmation and option sheets. Rendered through NavService, so any
// service can raise them without a BuildContext.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../di.dart';
import '../services/nav_service.dart';
import '../services/toast_service.dart';
import '../theme.dart';
import 'nf_button.dart';

class NfToastHost extends SignalWidget {
  const NfToastHost({super.key});

  @override
  Widget build(BuildContext context) {
    final service = getIt<ToastService>();
    final toasts = service.toasts.value;
    return Positioned(
      left: 16,
      right: 16,
      bottom: 88 + MediaQuery.paddingOf(context).bottom,
      child: IgnorePointer(
        ignoring: toasts.every((toast) => toast.leaving),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final toast in toasts)
              _ToastCard(toast, service, key: ValueKey(toast.id)),
          ],
        ),
      ),
    );
  }
}

/// Springs up into place as it arrives, and drops away as it goes, with the
/// rest closing up around it either way.
class _ToastCard extends StatefulWidget {
  const _ToastCard(this.toast, this.service, {super.key});
  final Toast toast;
  final ToastService service;

  @override
  State<_ToastCard> createState() => _ToastCardState();
}

class _ToastCardState extends State<_ToastCard> with TickerProviderStateMixin {
  late final _arrive = AnimationController(
    vsync: this,
    duration: NfMotion.toastIn,
  );
  late final _leave = AnimationController(
    vsync: this,
    duration: NfMotion.toastOut + NfMotion.toastReflow,
  );

  /// The room it takes, opening and closing over the reflow's time.
  late final _room = CurvedAnimation(
    parent: _arrive,
    curve: Interval(
      0,
      NfMotion.toastReflow.inMicroseconds / NfMotion.toastIn.inMicroseconds,
      curve: NfMotion.easeOut,
    ),
  );
  late final _closing = CurvedAnimation(
    parent: _leave,
    curve: Interval(
      NfMotion.toastOut.inMicroseconds /
          (NfMotion.toastOut + NfMotion.toastReflow).inMicroseconds,
      1,
      curve: NfMotion.easeOut,
    ),
  );
  late final _fading = CurvedAnimation(
    parent: _leave,
    curve: Interval(
      0,
      NfMotion.toastOut.inMicroseconds /
          (NfMotion.toastOut + NfMotion.toastReflow).inMicroseconds,
      curve: NfMotion.easeOut,
    ),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (MediaQuery.disableAnimationsOf(context)) {
      _arrive.value = 1;
      if (widget.toast.leaving) _leave.value = 1;
    } else if (_arrive.isDismissed) {
      unawaited(_arrive.forward());
    }
  }

  @override
  void didUpdateWidget(_ToastCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!widget.toast.leaving || oldWidget.toast.leaving) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      _leave.value = 1;
    } else {
      unawaited(_leave.forward());
    }
  }

  @override
  void dispose() {
    _room.dispose();
    _closing.dispose();
    _fading.dispose();
    _arrive.dispose();
    _leave.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: Listenable.merge([_arrive, _leave]),
    builder: (context, child) {
      final arrived = NfMotion.spring.transform(_arrive.value);
      final gone = _fading.value;
      return Align(
        alignment: Alignment.topCenter,
        heightFactor: _room.value * (1 - _closing.value),
        child: Opacity(
          opacity: (_arrive.value * 3).clamp(0.0, 1.0) * (1 - gone),
          child: Transform.translate(
            offset: Offset(
              0,
              NfMotion.toastRise * (1 - arrived) + NfMotion.toastFall * gone,
            ),
            child: child,
          ),
        ),
      );
    },
    child: _card(),
  );

  Widget _card() {
    final toast = widget.toast;
    final (icon, color) = switch (toast.kind) {
      ToastKind.success => (PhosphorIconsFill.checkCircle, NfColors.success),
      ToastKind.error => (PhosphorIconsFill.warningCircle, NfColors.danger),
      ToastKind.info => (PhosphorIconsRegular.info, NfColors.text2),
    };
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: Material(
          color: NfColors.bgRaised,
          elevation: 8,
          shadowColor: Colors.black,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(NfRadii.m),
            side: const BorderSide(color: NfColors.lineStrong),
          ),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(14, 12, 10, 12),
            child: Row(
              children: [
                Icon(icon, size: 18, color: color),
                const SizedBox(width: 10),
                Expanded(child: Text(toast.message, style: nfText(14))),
                if (toast.actionLabel != null)
                  TextButton(
                    onPressed: () {
                      widget.service.dismiss(toast.id);
                      toast.action?.call();
                    },
                    child: Text(
                      toast.actionLabel!,
                      style: nfText(13, weight: 600, color: NfColors.accent),
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

Future<bool> confirmAction({
  required String title,
  required String message,
  required String confirmLabel,
  String cancelLabel = 'Cancel',
  bool danger = false,
}) async {
  final result = await getIt<NavService>().openSheet<bool>(
    (context) => SingleChildScrollView(
      padding: const EdgeInsets.all(22),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(title, style: NfType.sectionTitle),
          const SizedBox(height: 8),
          Text(message, style: NfType.bodyMuted),
          const SizedBox(height: 20),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 10,
            runSpacing: 8,
            children: [
              NfButton(
                label: cancelLabel,
                style: NfButtonStyle.ghost,
                onPressed: () => Navigator.of(context).pop(false),
              ),
              NfButton(
                label: confirmLabel,
                style: danger ? NfButtonStyle.danger : NfButtonStyle.primary,
                onPressed: () => Navigator.of(context).pop(true),
              ),
            ],
          ),
        ],
      ),
    ),
  );
  return result ?? false;
}

class NfOption<T> {
  const NfOption(this.value, this.label, {this.detail, this.leading});
  final T value;
  final String label;
  final String? detail;
  final Widget? leading;
}

/// Choose one of [options] from a sheet. Completes with null when dismissed.
Future<T?> pickOption<T>({
  required String title,
  required List<NfOption<T>> options,
  String? subtitle,
  T? selected,
}) => getIt<NavService>().openSheet<T>(
  (context) => NfOptionList<T>(
    title: title,
    subtitle: subtitle,
    options: options,
    selected: selected,
    onPick: (value) => Navigator.of(context).pop(value),
  ),
);

/// What [pickOption] shows, for a sheet with more to it: [footer] follows the
/// options.
class NfOptionList<T> extends StatelessWidget {
  const NfOptionList({
    super.key,
    required this.title,
    required this.options,
    required this.onPick,
    this.subtitle,
    this.selected,
    this.footer,
  });

  final String title;
  final List<NfOption<T>> options;
  final ValueChanged<T> onPick;
  final String? subtitle;
  final T? selected;
  final Widget? footer;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Padding(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 8),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              title,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: NfType.sectionTitle,
            ),
            if (subtitle case final subtitle?) ...[
              const SizedBox(height: 2),
              Text(
                subtitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: NfType.small,
              ),
            ],
          ],
        ),
      ),
      Flexible(
        child: ListView(
          shrinkWrap: true,
          padding: const EdgeInsets.only(bottom: 16),
          children: [
            for (final option in options)
              InkWell(
                onTap: () => onPick(option.value),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 22,
                    vertical: 12,
                  ),
                  child: Row(
                    children: [
                      if (option.leading != null) ...[
                        option.leading!,
                        const SizedBox(width: 12),
                      ],
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(option.label, style: NfType.body),
                            if (option.detail != null)
                              Text(option.detail!, style: NfType.caption),
                          ],
                        ),
                      ),
                      if (option.value == selected)
                        const Icon(
                          PhosphorIconsBold.check,
                          size: 18,
                          color: NfColors.accent,
                        ),
                    ],
                  ),
                ),
              ),
            ?footer,
          ],
        ),
      ),
    ],
  );
}
