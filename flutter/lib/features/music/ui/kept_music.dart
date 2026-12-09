// SPDX-License-Identifier: AGPL-3.0-only
//
// Downloads' Music section: each kept album, discography, playlist or
// station as one row (its tracks are many downloads), how far it's come,
// and Remove.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../layout/window.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../downloads/downloads_service.dart';
import '../offline/music_offline.dart';
import 'offline_music.dart';

class KeptMusicList extends StatelessWidget {
  const KeptMusicList({super.key});

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final offline = getIt<MusicOffline>();
      final downloads = getIt<DownloadsService>();
      final sources = [...offline.manifest.value.sources]
        ..sort((a, b) => b.addedAt.compareTo(a.addedAt));
      final sizes = {
        for (final item in downloads.items.value) item.work.id: item.sizeBytes,
      };
      final gutter = context.gutter;
      return Column(
        children: [
          for (final source in sources)
            Padding(
              padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 6),
              child: Row(
                children: [
                  OfflineArt(
                    trackId: source.cover,
                    size: 52,
                    radius: NfRadii.s,
                  ),
                  const SizedBox(width: 14),
                  Expanded(
                    child: Builder(
                      builder: (context) {
                        final progress = offline.progressOf(source.key);
                        final kept = source.trackIds.fold<int>(
                          0,
                          (sum, id) => sum + (sizes[id] ?? 0),
                        );
                        final done = progress.done >= progress.total;
                        return Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              source.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: nfText(14.5, weight: 600),
                            ),
                            Text(
                              [
                                source.subtitle,
                                done
                                    ? '${progress.total} '
                                          '${progress.total == 1 ? 'track' : 'tracks'}'
                                    : '${progress.done} of ${progress.total}',
                                if (kept > 0) bytes(kept),
                              ].where((s) => s.isNotEmpty).join(' · '),
                              style: NfType.caption,
                            ),
                            if (!done) ...[
                              const SizedBox(height: 6),
                              NfProgressBar(
                                value: progress.total == 0
                                    ? 0
                                    : progress.done / progress.total,
                              ),
                            ],
                          ],
                        );
                      },
                    ),
                  ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.trash,
                    label: 'Remove ${source.title}',
                    color: NfColors.text2,
                    size: 38,
                    iconSize: 18,
                    onPressed: () => unawaited(() async {
                      final sure = await confirmAction(
                        title: 'Remove “${source.title}”?',
                        message:
                            'Its tracks leave this device, unless something '
                            'else you kept holds them.',
                        confirmLabel: 'Remove',
                      );
                      if (sure) await offline.removeSource(source.key);
                    }()),
                  ),
                ],
              ),
            ),
        ],
      );
    },
  );
}
