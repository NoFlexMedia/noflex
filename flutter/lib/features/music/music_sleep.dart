// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's sleep timer: a few minutes' choices or the end of the playing
// track, the last stretch faded out, then a pause. A port of
// `lib/ts/music/sleep.ts`, which the web and the TV run; books keep their
// own, longer timer (`features/books/`).

import 'dart:async';
import 'dart:math' as math;

/// The minutes music's timer offers, beside Off and End of track.
const musicSleepMinutes = [15, 30, 45, 60];

/// Music fades over a shorter stretch than a book: a track's own ending is
/// rarely longer.
const musicSleepFadeMs = 10000;

/// How often a running timer looks at the clock: often enough for the fade
/// to step smoothly.
const musicSleepTick = Duration(milliseconds: 250);

/// A running timer: out at [endsAtMs] (held back while paused), or as queue
/// item [itemId] ends.
sealed class MusicSleep {
  const MusicSleep();
}

final class SleepAfterMinutes extends MusicSleep {
  const SleepAfterMinutes(this.minutes, this.endsAtMs);
  final int minutes;

  /// On the timer's clock, in milliseconds.
  final int endsAtMs;
}

final class SleepAfterTrack extends MusicSleep {
  const SleepAfterTrack(this.itemId);
  final int itemId;
}

/// The volume, 0 to 1, with [leftMs] to go: full until the fade, then down
/// to silence.
double musicSleepVolume(int leftMs) =>
    (leftMs / musicSleepFadeMs).clamp(0.0, 1.0);

/// "15 min", "1 h".
String sleepChoiceLabel(int minutes) =>
    minutes % 60 == 0 ? '${minutes ~/ 60} h' : '$minutes min';

/// What the player tells the timer, and what the timer has it do.
abstract interface class SleepHost {
  /// Whether music is playing here now.
  bool get playing;

  /// The queue item playing and how long it has left; null with nothing.
  ({int itemId, int leftMs})? get track;

  /// Scale the volume by [gain] (0 to 1) without touching the listener's own
  /// setting.
  void fade(double gain);

  /// Time's up: pause, and say so.
  void expire();

  /// The timer started, moved or stopped.
  void changed(MusicSleep? sleep);
}

/// One running sleep timer. A minutes timer stands still while nothing
/// plays, so a pause never eats into it; an end-of-track timer follows the
/// item it was set on, and runs out at once if the queue has moved past it.
class SleepTimer {
  SleepTimer(this._host, {int Function()? now})
    : _now = now ?? (() => DateTime.now().millisecondsSinceEpoch);

  final SleepHost _host;
  final int Function() _now;
  Timer? _timer;
  var _last = 0;
  MusicSleep? sleep;

  /// Starts a timer of [minutes], or to the end of the track with
  /// [endOfTrack], replacing any; with neither, turns it off.
  void set({int? minutes, bool endOfTrack = false}) {
    _stop();
    final now = _now();
    if (endOfTrack) {
      final track = _host.track;
      sleep = track == null ? null : SleepAfterTrack(track.itemId);
    } else if (minutes != null) {
      sleep = SleepAfterMinutes(minutes, now + minutes * 60000);
    } else {
      sleep = null;
    }
    _host
      ..fade(1)
      ..changed(sleep);
    if (sleep == null) return;
    _last = now;
    _timer = Timer.periodic(musicSleepTick, (_) => tick());
  }

  /// How long until the timer runs out; null without one.
  int? get leftMs => switch (sleep) {
    null => null,
    SleepAfterMinutes(:final endsAtMs) => math.max(0, endsAtMs - _now()),
    SleepAfterTrack(:final itemId) =>
      _host.track?.itemId == itemId ? math.max(0, _host.track!.leftMs) : 0,
  };

  /// Looks at the clock: holds a paused timer, fades, or runs out. Called on
  /// an interval while one runs.
  void tick() {
    final running = sleep;
    if (running == null) return;
    final now = _now();
    final since = now - _last;
    _last = now;
    if (!_host.playing) {
      if (running is SleepAfterMinutes) {
        sleep = SleepAfterMinutes(running.minutes, running.endsAtMs + since);
        _host.changed(sleep);
      }
      return;
    }
    final left = leftMs ?? 0;
    // A track's end is caught a tick early, so the next track never starts
    // under the pause.
    final margin = running is SleepAfterTrack
        ? musicSleepTick.inMilliseconds
        : 0;
    if (left > margin) {
      _host.fade(musicSleepVolume(left));
      return;
    }
    _stop();
    sleep = null;
    _host
      ..expire()
      ..fade(1)
      ..changed(null);
  }

  void dispose() => _stop();

  void _stop() {
    _timer?.cancel();
    _timer = null;
  }
}
