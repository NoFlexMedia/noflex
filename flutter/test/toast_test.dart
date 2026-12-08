// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/widgets/nf_overlays.dart';

void main() {
  setUp(() => getIt.registerSingleton(ToastService()));
  tearDown(getIt.reset);

  Widget host() => const MaterialApp(home: Stack(children: [NfToastHost()]));

  testWidgets('a toast is drawn while it leaves, then goes', (tester) async {
    final toasts = getIt<ToastService>();
    await tester.pumpWidget(host());
    toasts.show('Saved');
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    expect(find.text('Saved'), findsOneWidget);

    await tester.pump(const Duration(milliseconds: 3800));
    expect(toasts.toasts.value.single.leaving, isTrue);
    await tester.pump(const Duration(milliseconds: 100));
    expect(find.text('Saved'), findsOneWidget);

    await tester.pumpAndSettle();
    expect(toasts.toasts.value, isEmpty);
    expect(find.text('Saved'), findsNothing);
  });

  testWidgets('an error stays longer', (tester) async {
    final toasts = getIt<ToastService>();
    await tester.pumpWidget(host());
    toasts.show('Couldn’t save', kind: ToastKind.error);
    await tester.pump(const Duration(milliseconds: 4200));
    expect(toasts.toasts.value.single.leaving, isFalse);
    await tester.pump(const Duration(milliseconds: 2800));
    expect(toasts.toasts.value.single.leaving, isTrue);
    await tester.pumpAndSettle();
  });
}
