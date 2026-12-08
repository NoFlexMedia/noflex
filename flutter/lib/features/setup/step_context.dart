// SPDX-License-Identifier: AGPL-3.0-only

import '../admin/admin_controller.dart';
import 'setup_guide.dart';
import 'setup_progress.dart';

/// What the guide hands each step.
class StepContext {
  const StepContext({
    required this.admin,
    required this.setNav,
    required this.go,
    required this.toAdmin,
    required this.finish,
  });

  /// Administration's shared reads: libraries, users and plugins.
  final AdminController admin;

  /// The footer, for this step only; claimed as the step was entered.
  final SetNav setNav;

  /// Moves to another step.
  final void Function(SetupStep step) go;

  /// Leaves the guide for Administration, at [section] when given.
  final void Function([AdminSection? section]) toAdmin;

  /// Records the guide finished and leaves it: for home, or Administration.
  final void Function({bool admin}) finish;
}
