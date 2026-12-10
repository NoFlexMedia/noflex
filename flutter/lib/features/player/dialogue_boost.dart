// SPDX-License-Identifier: AGPL-3.0-only
//
// Dialogue boost on this device: the server's chain, as
// noflex_transcoder::ffmpeg_argv::dialogue_boost_filter defines it, run in
// libmpv's own audio filters. Change a number there and here together.

const dialogueBoostTitle = 'Dialogue boost';
const dialogueBoostDetail =
    'Lift speech above music and effects, and even out loud scenes.';

/// The label the boost's filter goes by in mpv's `af`.
const dialogueBoostLabel = 'dialogue';

const _shaping =
    'highpass=f=120,equalizer=f=2500:t=q:w=0.9:g=4,'
    'acompressor=threshold=-24dB:ratio=3:attack=10:release=250:knee=2.82843:makeup=6dB,'
    'alimiter=limit=-1dB:level=disabled';

/// The lavfi graph for a track of [channels]: down to stereo with the centre
/// lifted, then the shaping every layout shares.
String dialogueBoostGraph(int channels) {
  // `pan` skips a channel its source lacks. Below seven channels no common
  // layout has both side and back pairs, so naming both takes whichever is
  // there; from seven on, every common layout has sides.
  final downmix = switch (channels) {
    <= 1 => 'pan=stereo|c0=c0|c1=c0',
    2 => null,
    <= 6 => 'pan=stereo|FL=0.6*FL+FC+0.4*SL+0.4*BL|FR=0.6*FR+FC+0.4*SR+0.4*BR',
    _ => 'pan=stereo|FL=0.6*FL+FC+0.4*SL|FR=0.6*FR+FC+0.4*SR',
  };
  return [?downmix, _shaping].join(',');
}

/// mpv's `af` for the boost on a track of [channels].
String dialogueBoostFilter(int channels) =>
    '@$dialogueBoostLabel:lavfi=[${dialogueBoostGraph(channels)}]';
