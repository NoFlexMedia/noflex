// SPDX-License-Identifier: AGPL-3.0-only
//
// Recording the setup guide's progress, opening it, and the footer a step may
// take over.

import 'dart:async';

import 'package:built_value/json_object.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/set_preference.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import 'setup_progress.dart';
import 'guide_screen.dart';

/// Opens the guide over the app, at [step] or where the administrator left
/// off.
Future<void> openSetupGuide({SetupStep? step}) =>
    getIt<NavService>().pushFullWindow<void>(SetupGuideScreen(initial: step));

// A failed save leaves the guide where the session thinks it is; the next step
// saves the whole record again.
Future<void> _save(SetupProgress progress) async {
  try {
    await getIt<GraphqlService>().run(
      GSetPreferenceReq(
        (b) => b.vars
          ..key = setupGuideKey
          ..value = JsonObject(progress.toJson()),
      ),
    );
  } on Exception {
    return;
  }
}

void markSeen(SetupStep step) {
  final session = getIt<SessionService>();
  final now = session.setupProgress.value;
  if (now.saw(step)) return;
  final next = now.seeing(step);
  session.setupProgress.value = next;
  unawaited(_save(next));
}

void finishSetup() {
  final session = getIt<SessionService>();
  if (session.setupProgress.value == SetupProgress.all) return;
  session.setupProgress.value = SetupProgress.all;
  unawaited(_save(SetupProgress.all));
}

/// What a step's main button does before moving on. Completing with true keeps
/// the guide on the step.
typedef StepAction = Future<bool> Function();

/// The footer's main button as a step wants it: what it says, whether it's
/// ready, whether Skip for now shows, and what it does first.
@immutable
class NavSpec {
  const NavSpec({
    this.label = 'Continue',
    this.disabled = false,
    this.skip = true,
    this.action,
  });

  final String label;
  final bool disabled;
  final bool skip;
  final StepAction? action;

  @override
  bool operator ==(Object other) =>
      other is NavSpec &&
      other.label == label &&
      other.disabled == disabled &&
      other.skip == skip &&
      other.action == action;

  @override
  int get hashCode => Object.hash(label, disabled, skip, action);
}

/// Sets the footer for the step that was given it.
typedef SetNav = void Function(NavSpec spec);

/// The footer's main button, which the step on screen may take over through
/// the [SetNav] it's given. A step leaving stays mounted while it animates out,
/// and what it sets then is dropped rather than landing on the step after.
///
/// A step sets its footer as it mounts, which is mid-build, when nothing else
/// may be marked to rebuild; what's set then lands just after the frame, so
/// the footer changes once per step rather than to "Continue" and on again.
class StepNav {
  final spec = signal(const NavSpec());

  /// The action is running.
  final busy = signal(false);

  var _generation = 0;
  NavSpec? _pending;
  var _scheduled = false;

  SetNav claim() {
    final generation = _generation;
    return (next) {
      if (generation == _generation) _write(next);
    };
  }

  /// Before the next step mounts, however it was reached.
  void reset() {
    _generation++;
    busy.value = false;
    _defer(const NavSpec());
  }

  void _write(NavSpec next) {
    final building =
        SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks;
    if (building || _scheduled) {
      _defer(next);
    } else {
      spec.value = next;
    }
  }

  void _defer(NavSpec next) {
    _pending = next;
    if (_scheduled) return;
    _scheduled = true;
    SchedulerBinding.instance
      ..addPostFrameCallback((_) {
        _scheduled = false;
        final pending = _pending;
        _pending = null;
        if (pending != null) spec.value = pending;
      })
      ..ensureVisualUpdate();
  }
}
