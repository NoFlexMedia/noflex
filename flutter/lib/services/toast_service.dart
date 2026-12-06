// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';

import '../theme.dart';
import 'tokens.dart';

enum ToastKind { info, success, error }

class Toast {
  const Toast(
    this.id,
    this.message,
    this.kind, {
    this.actionLabel,
    this.action,
    this.leaving = false,
  });
  final int id;
  final String message;
  final ToastKind kind;
  final String? actionLabel;
  final void Function()? action;

  /// On its way out: still drawn while it fades and the others close up.
  final bool leaving;

  Toast _leave() => Toast(
    id,
    message,
    kind,
    actionLabel: actionLabel,
    action: action,
    leaving: true,
  );
}

class ToastService {
  final toasts = signal<List<Toast>>(const []);
  int _next = 0;

  void show(
    String message, {
    ToastKind kind = ToastKind.info,
    String? actionLabel,
    void Function()? action,
  }) {
    final toast = Toast(
      _next++,
      message,
      kind,
      actionLabel: actionLabel,
      action: action,
    );
    toasts.value = [...toasts.value, toast];
    Timer(
      kind == ToastKind.error ? NfMotion.toastErrorLife : NfMotion.toastLife,
      () => dismiss(toast.id),
    );
  }

  void dismiss(int id) {
    if (!toasts.value.any((toast) => toast.id == id && !toast.leaving)) return;
    toasts.value = [
      for (final toast in toasts.value) toast.id == id ? toast._leave() : toast,
    ];
    Timer(
      NfMotion.toastOut + NfMotion.toastReflow,
      () => toasts.value = [
        for (final toast in toasts.value)
          if (toast.id != id) toast,
      ],
    );
  }

  /// Run a user-triggered action: failures surface as a toast, success can
  /// confirm with one. Returns the result, or null when it failed.
  Future<T?> attempt<T>(Future<T> Function() action, {String? success}) async {
    try {
      final result = await action();
      if (success != null) show(success, kind: ToastKind.success);
      return result;
    } on SessionExpired {
      return null;
    } on Exception catch (error) {
      show(error.toString(), kind: ToastKind.error);
      return null;
    }
  }
}
