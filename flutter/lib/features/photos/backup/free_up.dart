// SPDX-License-Identifier: AGPL-3.0-only
//
// Deleting the device's own copies of what the library has. The backup
// index only remembers what the library had; just before anything goes,
// the library is asked again whether it keeps each file's exact bytes, by
// checksum, a Live Photo's clip as well as its still.

import 'package:flutter/foundation.dart';
import 'package:intl/intl.dart';

import '../../../utils/format.dart';

/// A file the library keeps exactly as uploaded, by `photoOriginalsHeld`.
typedef HeldOriginal = ({bool optimized, DateTime? discardAt});

/// One device photo or video, and the checksums of everything deleting it
/// removes from the device: its file, and a Live Photo's clip. Null where
/// what's on the device now hasn't been hashed.
typedef DeviceCopy = ({String id, List<String?> checksums, int bytes});

/// What deleting some device copies comes to, by the library's answer.
@immutable
class DeviceDeletion {
  const DeviceDeletion({
    required this.copies,
    required this.ids,
    required this.bytes,
    required this.optimized,
    required this.firstDiscard,
    required this.unconfirmed,
  });

  /// Everything asked about, to ask again with just before deleting.
  final List<DeviceCopy> copies;

  /// Those the library keeps exactly, which may go.
  final List<String> ids;
  final int bytes;

  /// Of [ids], how many the library keeps only as the storage saver's copy
  /// once their originals go, the first of them at [firstDiscard].
  final int optimized;
  final DateTime? firstDiscard;

  /// Asked about but staying: the library lacks them as they are here.
  final int unconfirmed;
}

DeviceDeletion planDeviceDeletion(
  List<DeviceCopy> copies,
  Map<String, HeldOriginal> held,
) {
  final ids = <String>[];
  var bytes = 0, optimized = 0, unconfirmed = 0;
  DateTime? firstDiscard;
  for (final copy in copies) {
    final kept = [for (final sum in copy.checksums) held[sum]];
    if (kept.isEmpty || kept.contains(null)) {
      unconfirmed++;
      continue;
    }
    ids.add(copy.id);
    bytes += copy.bytes;
    final saver = kept.nonNulls.where((original) => original.optimized);
    if (saver.isEmpty) continue;
    optimized++;
    for (final original in saver) {
      final at = original.discardAt;
      if (at != null && (firstDiscard == null || at.isBefore(firstDiscard))) {
        firstDiscard = at;
      }
    }
  }
  return DeviceDeletion(
    copies: copies,
    ids: ids,
    bytes: bytes,
    optimized: optimized,
    firstDiscard: firstDiscard,
    unconfirmed: unconfirmed,
  );
}

String _many(int count, String one, String many) =>
    '$count ${count == 1 ? one : many}';

/// The question before deleting what [deletion] may: what goes, and plainly
/// when the library will keep only the storage saver's copy.
({String title, String message}) deviceDeletionPrompt(DeviceDeletion deletion) {
  final count = deletion.ids.length;
  final one = count == 1;
  final lines = [
    if (deletion.bytes > 0) 'It frees ${bytes(deletion.bytes)}.',
    one
        ? 'Your NoFlex library has it exactly as it is here.'
        : 'Your NoFlex library has each of them exactly as it is here.',
  ];
  if (deletion.optimized > 0) {
    final which = deletion.optimized == count
        ? (one ? 'it' : 'all of them')
        : '${deletion.optimized} of them';
    final from = deletion.firstDiscard == null
        ? ''
        : ' from ${DateFormat.yMMMd().format(deletion.firstDiscard!.toLocal())}';
    lines.add(
      'Storage saver keeps only a smaller copy of $which: the server '
      'deletes ${deletion.optimized == 1 ? 'the original' : 'their originals'}'
      '$from. Once removed from this phone, '
      '${deletion.optimized == 1 ? 'that original is' : 'those originals are'} '
      'gone for good.',
    );
  }
  if (deletion.unconfirmed > 0) {
    lines.add(
      '${_many(deletion.unconfirmed, 'more stays', 'more stay')} on this '
      'phone, as the library doesn’t have '
      '${deletion.unconfirmed == 1 ? 'it' : 'them'} as '
      '${deletion.unconfirmed == 1 ? 'it is' : 'they are'} now.',
    );
  }
  return (
    title:
        'Remove ${_many(count, 'photo or video', 'photos and videos')} '
        'from this phone?',
    message: lines.join(' '),
  );
}
