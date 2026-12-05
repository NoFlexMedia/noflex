// SPDX-License-Identifier: AGPL-3.0-only
//
// Where a run of memories shown as stories is, and its clock, as the web's
// `MemoryStory.svelte` keeps them: each photo shows for a few seconds once
// it's loaded, then the next, and the next memory after the last. Holding
// pauses it. The widget feeds it frame times; tests feed it their own.

import 'package:signals_flutter/signals_flutter.dart';

/// How long each photo shows.
const storyShow = Duration(milliseconds: 5000);

/// How long a press lasts before it's a hold that pauses, not a tap.
const storyHold = Duration(milliseconds: 220);

class StoryClock {
  StoryClock({required List<int> lengths, int start = 0})
    : lengths = signal(lengths),
      which = signal(start.clamp(0, lengths.isEmpty ? 0 : lengths.length - 1));

  /// How many photos each memory has.
  final Signal<List<int>> lengths;
  final Signal<int> which;
  final step = signal(0);

  /// How far through the photo shown, 0 to 1.
  final progress = signal(0.0);
  final paused = signal(false);
  final held = signal(false);

  /// The photo shown is on screen; the clock waits for it.
  final loaded = signal(false);

  /// Gone past the last photo, or closed.
  final closed = signal(false);

  late final running = computed(
    () => loaded.value && !paused.value && !held.value && !closed.value,
  );

  /// [elapsed] has passed on the clock.
  void tick(Duration elapsed) {
    if (!running.value) return;
    final next =
        progress.value + elapsed.inMicroseconds / storyShow.inMicroseconds;
    if (next >= 1) {
      this.next();
    } else {
      progress.value = next;
    }
  }

  void _show(int memory, int photo) => batch(() {
    which.value = memory;
    step.value = photo;
    progress.value = 0;
    loaded.value = false;
  });

  void next() {
    final lengths = this.lengths.value;
    final which = this.which.value, step = this.step.value;
    if (lengths.isEmpty) {
      closed.value = true;
    } else if (step < lengths[which] - 1) {
      _show(which, step + 1);
    } else if (which < lengths.length - 1) {
      _show(which + 1, 0);
    } else {
      closed.value = true;
    }
  }

  void back() {
    final which = this.which.value, step = this.step.value;
    if (step > 0) {
      _show(which, step - 1);
    } else if (which > 0) {
      _show(which - 1, lengths.value[which - 1] - 1);
    } else {
      progress.value = 0;
    }
  }

  /// The memory shown is hidden: on to the next, or back to the one before
  /// when it was the last.
  void hidden() => batch(() {
    final lengths = [...this.lengths.value]..removeAt(which.value);
    this.lengths.value = lengths;
    if (lengths.isEmpty) {
      closed.value = true;
    } else {
      _show(which.value.clamp(0, lengths.length - 1), 0);
    }
  });
}
