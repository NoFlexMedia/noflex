// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/memories/story_clock.dart';

const frame = Duration(milliseconds: 16);

/// Run the clock for [length] in frames, as a ticker would.
void run(StoryClock clock, Duration length) {
  for (var at = Duration.zero; at < length; at += frame) {
    clock.tick(frame);
  }
}

void main() {
  test('each photo shows for five seconds once it is loaded', () {
    final clock = StoryClock(lengths: [3, 2]);
    run(clock, const Duration(seconds: 2));
    // Nothing runs until the photo is on screen.
    expect(clock.progress.value, 0);
    clock.loaded.value = true;
    run(clock, const Duration(milliseconds: 2496));
    expect(clock.progress.value, closeTo(0.5, 0.01));
    expect(clock.step.value, 0);
    run(clock, const Duration(milliseconds: 2600));
    expect(clock.step.value, 1);
    expect(clock.progress.value, 0);
    // The next photo waits to load in turn.
    expect(clock.loaded.value, isFalse);
  });

  test('holding or pausing stops the clock where it is', () {
    final clock = StoryClock(lengths: [2])..loaded.value = true;
    run(clock, const Duration(seconds: 1));
    final at = clock.progress.value;
    clock.held.value = true;
    run(clock, const Duration(seconds: 10));
    expect(clock.progress.value, at);
    clock.held.value = false;
    clock.paused.value = true;
    run(clock, const Duration(seconds: 10));
    expect(clock.progress.value, at);
    clock.paused.value = false;
    run(clock, const Duration(seconds: 1));
    expect(clock.progress.value, greaterThan(at));
  });

  test('taps step through memories and close after the last', () {
    final clock = StoryClock(lengths: [2, 1], start: 0);
    clock.next();
    expect((clock.which.value, clock.step.value), (0, 1));
    clock.next();
    expect((clock.which.value, clock.step.value), (1, 0));
    clock.back();
    expect((clock.which.value, clock.step.value), (0, 1));
    clock
      ..back()
      ..back();
    expect((clock.which.value, clock.step.value), (0, 0));
    clock
      ..next()
      ..next()
      ..next();
    expect(clock.closed.value, isTrue);
  });

  test('the last photo running out closes it', () {
    final clock = StoryClock(lengths: [1])..loaded.value = true;
    run(clock, const Duration(milliseconds: 5100));
    expect(clock.closed.value, isTrue);
  });

  test('hiding a memory goes on to the next, or back from the last', () {
    final clock = StoryClock(lengths: [2, 3, 1], start: 1)..next();
    clock.hidden();
    expect((clock.which.value, clock.step.value), (1, 0));
    expect(clock.lengths.value, [2, 1]);
    clock.hidden();
    expect(clock.which.value, 0);
    clock.hidden();
    expect(clock.closed.value, isTrue);
  });
}
