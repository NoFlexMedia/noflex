// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import 'download_models.dart';
import 'downloads_service.dart';

const _defaultEpisodeCount = 3;
const _minEpisodeCount = 1;
const _maxEpisodeCount = 20;

enum _SeriesEdit { save, stop }

String nextUnwatchedEpisodes(int count) =>
    count == 1 ? 'Next unwatched episode' : 'Next $count unwatched episodes';

Future<void> openSeriesDownloadSheet({
  required String seriesId,
  required String title,
  int? episodeCount,
  bool paused = false,
}) async {
  final count = signal(episodeCount ?? _defaultEpisodeCount);
  final pause = signal(paused);
  final edit = signal<_SeriesEdit?>(null);
  final downloads = getIt<DownloadsService>();
  final toasts = getIt<ToastService>();
  final following = episodeCount != null;
  await getIt<NavService>().openSheet<void>(
    (context) => SignalBuilder(
      builder: (context) {
        final chosenCount = count.value;
        final isPaused = pause.value;
        final pending = edit.value;
        final working = pending != null;

        Future<void> apply(
          _SeriesEdit action,
          Future<void> Function() mutation,
          String success,
        ) async {
          if (edit.peek() != null) return;
          final route = ModalRoute.of(context);
          edit.value = action;
          final done = await toasts.attempt(() async {
            await mutation();
            return true;
          }, success: success);
          edit.value = null;
          if (done == true && context.mounted && route?.isCurrent == true) {
            Navigator.of(context).pop();
          }
        }

        return SafeArea(
          top: false,
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(22),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  following ? 'Series downloads' : 'Auto-download episodes',
                  style: NfType.sectionTitle,
                ),
                const SizedBox(height: 3),
                Text(title, style: NfType.body),
                const SizedBox(height: 14),
                Text(
                  'Download the next unwatched episodes from your library to this device. NoFlex checks while the app is running. Queued transfers can continue in the background.',
                  style: NfType.small,
                ),
                const SizedBox(height: 14),
                Row(
                  children: [
                    Expanded(
                      child: Text('Unwatched episodes', style: NfType.label),
                    ),
                    NfIconButton(
                      icon: PhosphorIconsRegular.minus,
                      label: 'Fewer episodes',
                      background: NfColors.surface2,
                      onPressed: working || chosenCount <= _minEpisodeCount
                          ? null
                          : () => count.value--,
                    ),
                    SizedBox(
                      width: MediaQuery.textScalerOf(context).scale(36),
                      child: Semantics(
                        liveRegion: true,
                        label: nextUnwatchedEpisodes(chosenCount),
                        excludeSemantics: true,
                        child: Text(
                          '$chosenCount',
                          textAlign: TextAlign.center,
                          style: NfType.sectionTitle.copyWith(
                            fontFeatures: NfType.tabular,
                          ),
                        ),
                      ),
                    ),
                    NfIconButton(
                      icon: PhosphorIconsRegular.plus,
                      label: 'More episodes',
                      background: NfColors.surface2,
                      onPressed: working || chosenCount >= _maxEpisodeCount
                          ? null
                          : () => count.value++,
                    ),
                  ],
                ),
                if (following) ...[
                  const SizedBox(height: 6),
                  SwitchListTile(
                    title: Text('Auto-download episodes', style: NfType.label),
                    subtitle: Text(
                      isPaused ? 'Paused' : 'On',
                      style: NfType.small,
                    ),
                    contentPadding: EdgeInsets.zero,
                    value: !isPaused,
                    onChanged: working ? null : (on) => pause.value = !on,
                  ),
                ],
                const Divider(height: 24),
                Text(
                  'After you finish an episode, NoFlex can remove its automatic copy on the next check after 24 hours. Manual downloads and episodes you keep stay on this device.',
                  style: NfType.small,
                ),
                const SizedBox(height: 18),
                Wrap(
                  alignment: WrapAlignment.spaceBetween,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: 10,
                  runSpacing: 8,
                  children: [
                    if (following)
                      NfButton(
                        label: 'Stop following…',
                        style: NfButtonStyle.ghost,
                        busy: pending == _SeriesEdit.stop,
                        onPressed: working
                            ? null
                            : () async {
                                final confirmed = await confirmAction(
                                  title: 'Stop auto-downloading “$title”?',
                                  message: 'Stopping can remove this series’ automatic copies sooner, even if you haven’t watched them. Manual downloads and episodes you’ve kept will stay.',
                                  confirmLabel: 'Stop following',
                                  danger: true,
                                );
                                if (!confirmed || !context.mounted) return;
                                await apply(
                                  _SeriesEdit.stop,
                                  () => downloads.removeSeriesSubscription(
                                    seriesId,
                                  ),
                                  'Series auto-downloads stopped',
                                );
                              },
                      )
                    else
                      NfButton(
                        label: 'Cancel',
                        style: NfButtonStyle.ghost,
                        onPressed: working
                            ? null
                            : () => Navigator.of(context).pop(),
                      ),
                    NfButton(
                      label: following ? 'Save changes' : 'Turn on',
                      style: NfButtonStyle.primary,
                      busy: pending == _SeriesEdit.save,
                      onPressed:
                          working ||
                              (following &&
                                  chosenCount == episodeCount &&
                                  isPaused == paused)
                          ? null
                          : () => apply(
                              _SeriesEdit.save,
                              () => downloads.saveSeriesSubscription(
                                seriesId,
                                episodeCount: chosenCount,
                                paused: isPaused,
                              ),
                              !following
                                  ? 'Series auto-downloads turned on'
                                  : isPaused != paused
                                  ? isPaused
                                        ? 'Series auto-downloads paused'
                                        : 'Series auto-downloads resumed'
                                  : 'Series download settings saved',
                            ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    ),
  );
}

Future<void> keepSeriesDownload(OfflineItem item) async {
  await getIt<ToastService>().attempt(
    () => getIt<DownloadsService>().keepDownload(item),
    success: 'Kept on this device',
  );
}

Future<void> confirmRemoveSeriesDownload(OfflineItem item) async {
  final confirmed = await confirmAction(
    title: 'Remove “${item.work.heading}”?',
    message:
        'It may download again if this series is still set to auto-download.',
    confirmLabel: 'Remove',
    danger: true,
  );
  if (!confirmed) return;
  await getIt<ToastService>().attempt(
    () => getIt<DownloadsService>().remove(item),
  );
}

enum _SeriesDownloadAction { keep, remove }

Future<void> openSeriesDownloadItemMenu(OfflineItem item) async {
  final choice = await pickOption<_SeriesDownloadAction>(
    title: item.work.heading,
    subtitle: item.work.subtitle,
    options: const [
      NfOption(
        _SeriesDownloadAction.keep,
        'Keep on this device',
        detail: 'Keep it after watching or stopping auto-downloads',
        leading: Icon(PhosphorIconsRegular.pushPin, size: 18),
      ),
      NfOption(
        _SeriesDownloadAction.remove,
        'Remove download',
        leading: Icon(PhosphorIconsRegular.trash, size: 18),
      ),
    ],
  );
  switch (choice) {
    case _SeriesDownloadAction.keep:
      await keepSeriesDownload(item);
    case _SeriesDownloadAction.remove:
      await confirmRemoveSeriesDownload(item);
    case null:
      return;
  }
}
