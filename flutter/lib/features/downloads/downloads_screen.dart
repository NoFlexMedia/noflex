// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../books/books.dart';
import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/network_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../browse/work_browser.dart';
import '../player/playback_service.dart';
import '../../widgets/nf_chip.dart';
import '../music/music_service.dart';
import '../music/ui/kept_music.dart';
import '../music/ui/music_bar.dart';
import '../music/ui/offline_music.dart';
import 'download_models.dart';
import 'downloads_service.dart';
import 'leave_account.dart';
import 'series_download_sheet.dart';

class DownloadsScreen extends SignalWidget {
  const DownloadsScreen({super.key, this.offline = false});

  /// Running without the server: no settings to change, nowhere else to go.
  final bool offline;

  @override
  Widget build(BuildContext context) {
    final downloads = getIt<DownloadsService>();
    // Music's tracks are listed by what was kept: an album, a playlist.
    final items = [
      for (final item in downloads.items.value)
        if (item.work.kind != 'TRACK') item,
    ]..sort((a, b) => b.addedAt.compareTo(a.addedAt));
    final music = downloads.music.value.sources;
    final session = getIt<SessionService>();
    final recommendationsOn = session.device.value?.smartDownloads ?? false;
    final usedBytes = downloads.usedBytes.value;
    final followed = offline
        ? const <DownloadSeriesSubscription>[]
        : downloads.seriesSubscriptions.value;
    final seriesItems = <String, List<OfflineItem>>{};
    if (followed.isNotEmpty) {
      for (final item in items) {
        final seriesId = item.subscriptionSeriesId;
        // The first part is the one that opens when you play the episode.
        if (item.origin == OfflineOrigin.subscription &&
            item.partIndex == 0 &&
            seriesId != null) {
          (seriesItems[seriesId] ??= []).add(item);
        }
      }
    }
    final gutter = context.gutter;
    final active = items.where((item) => !item.isFinished).toList();
    // An audiobook's later parts play with its first, so its row stands for
    // all of them.
    final finished = items
        .where(
          (item) =>
              item.isFinished &&
              !(item.partIndex > 0 && item.work.kind == 'AUDIO_BOOK'),
        )
        .toList();
    return SafeArea(
      child: CustomScrollView(
        slivers: [
          if (offline)
            const SliverToBoxAdapter(
              child: ColoredBox(
                color: NfColors.surface2,
                child: Padding(
                  padding: EdgeInsets.symmetric(horizontal: 16, vertical: 10),
                  child: OfflineServerBanner(
                    alignment: WrapAlignment.spaceBetween,
                  ),
                ),
              ),
            ),
          SliverPadding(
            padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 8),
            sliver: SliverToBoxAdapter(
              child: Row(
                children: [
                  Expanded(child: Text('Downloads', style: NfType.pageTitle)),
                  if (!offline)
                    NfIconButton(
                      icon: PhosphorIconsRegular.gearSix,
                      label: 'Download settings',
                      onPressed: () => getIt<NavService>().push(
                        const DownloadSettingsScreen(),
                      ),
                    ),
                ],
              ),
            ),
          ),
          if (usedBytes > 0 || recommendationsOn)
            SliverPadding(
              padding: EdgeInsets.symmetric(horizontal: gutter),
              sliver: SliverToBoxAdapter(
                child: Text(
                  [
                    if (usedBytes > 0) '${bytes(usedBytes)} on this device',
                    if (recommendationsOn) 'Recommendations on',
                  ].join(' · '),
                  style: NfType.small,
                ),
              ),
            ),
          if (followed.isNotEmpty) ...[
            _Heading('Followed series', gutter),
            SliverPadding(
              padding: EdgeInsets.symmetric(horizontal: gutter),
              sliver: SliverConstrainedCrossAxis(
                maxExtent: 640,
                sliver: SliverList.separated(
                  itemCount: followed.length,
                  separatorBuilder: (_, _) => const Divider(height: 1),
                  itemBuilder: (context, index) {
                    final series = followed[index];
                    return _SettingRow(
                      title: series.title,
                      detail: [
                        '${nextUnwatchedEpisodes(series.episodeCount)}${series.paused ? ' · Paused' : ''}',
                        _seriesFileStatus(
                          seriesItems[series.seriesId] ?? const [],
                        ),
                      ].join('\n'),
                      trailing: const Icon(
                        PhosphorIconsRegular.caretRight,
                        size: 16,
                        color: NfColors.text3,
                      ),
                      onTap: () => openSeriesDownloadSheet(
                        seriesId: series.seriesId,
                        title: series.title,
                        episodeCount: series.episodeCount,
                        paused: series.paused,
                      ),
                    );
                  },
                ),
              ),
            ),
          ],
          if (items.isEmpty && followed.isEmpty && music.isEmpty)
            SliverFillRemaining(
              hasScrollBody: false,
              child: NfState(
                icon: PhosphorIconsRegular.downloadSimple,
                title: 'Nothing downloaded yet',
                message: offline
                    ? 'What you download is here to watch, read or listen to without a connection.'
                    : recommendationsOn
                    ? 'Recommendations appear here when queued. You can also choose a series to auto-download from its page.'
                    : 'Download a title from its page, or set a series to auto-download its next unwatched episodes.',
                actionLabel: offline ? null : 'Download settings',
                onAction: offline
                    ? null
                    : () => getIt<NavService>().push(
                        const DownloadSettingsScreen(),
                      ),
              ),
            )
          else ...[
            if (active.isNotEmpty) ...[
              _Heading('In progress', gutter),
              _ItemList(items: active, allowKeep: !offline),
            ],
            if (music.isNotEmpty) ...[
              _Heading('Music', gutter),
              const SliverToBoxAdapter(child: KeptMusicList()),
            ],
            // Each kind under its own words: ready to watch, read or listen.
            for (final use in OfflineUse.values)
              if (finished.where((item) => OfflineUse.of(item.work.kind) == use)
                  case final ready when ready.isNotEmpty) ...[
                _Heading(use.ready, gutter),
                _ItemList(items: ready.toList(), allowKeep: !offline),
              ],
            const SliverToBoxAdapter(child: SizedBox(height: 32)),
          ],
        ],
      ),
    );
  }
}

String _seriesFileStatus(List<OfflineItem> items) {
  if (items.isEmpty) return 'No automatic episodes queued or downloaded';
  final counts = <OfflineStatus, int>{};
  for (final item in items) {
    counts.update(item.status, (count) => count + 1, ifAbsent: () => 1);
  }
  return [
    for (final (status, label) in const [
      (OfflineStatus.complete, 'ready'),
      (OfflineStatus.downloading, 'downloading'),
      (OfflineStatus.queued, 'queued'),
      (OfflineStatus.paused, 'paused transfer'),
      (OfflineStatus.failed, 'failed'),
    ])
      if (counts[status] case final count?)
        '$count $label${status == OfflineStatus.paused && count > 1 ? 's' : ''}',
  ].join(' · ');
}

class _Heading extends StatelessWidget {
  const _Heading(this.label, this.gutter);
  final String label;
  final double gutter;

  @override
  Widget build(BuildContext context) => SliverPadding(
    padding: EdgeInsets.fromLTRB(gutter, 24, gutter, 8),
    sliver: SliverToBoxAdapter(child: NfSectionHead(label)),
  );
}

const _itemTitleSize = 14.5;

/// One column on a phone, two once there's room, split on a fold if there is one.
class _ItemList extends StatelessWidget {
  const _ItemList({required this.items, required this.allowKeep});
  final List<OfflineItem> items;
  final bool allowKeep;

  @override
  Widget build(BuildContext context) => SliverPadding(
    padding: EdgeInsets.symmetric(horizontal: context.gutter),
    sliver: SliverLayoutBuilder(
      builder: (context, constraints) {
        final columns = constraints.crossAxisExtent >= 760 ? 2 : 1;
        final textScale =
            MediaQuery.textScalerOf(context).scale(_itemTitleSize) /
            _itemTitleSize;
        return SliverGrid.builder(
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: columns,
            crossAxisSpacing: 12,
            mainAxisSpacing: 10,
            mainAxisExtent: 104 * textScale.clamp(1.0, double.infinity),
          ),
          itemCount: items.length,
          itemBuilder: (context, index) =>
              _ItemRow(item: items[index], allowKeep: allowKeep),
        );
      },
    ),
  );
}

class _ItemRow extends SignalWidget {
  const _ItemRow({required this.item, required this.allowKeep});
  final OfflineItem item;
  final bool allowKeep;

  @override
  Widget build(BuildContext context) {
    final downloads = getIt<DownloadsService>();
    final network = getIt<NetworkService>();
    final wifiOnly =
        getIt<SessionService>().device.value?.downloadsWifiOnly ?? true;
    final waitingForWifi =
        !item.isFinished &&
        item.status == OfflineStatus.queued &&
        wifiOnly &&
        !network.unmetered.value;
    final status = switch (item.status) {
      OfflineStatus.complete when isBookKind(item.work.kind) => [
        bookKindLabel(item.work.kind),
        bytes(
          downloads
              .itemsFor(item.work.id)
              .fold<int>(0, (sum, part) => sum + part.sizeBytes),
        ),
      ].join(' · '),
      OfflineStatus.complete => [
        bytes(item.sizeBytes),
        if (item.origin == OfflineOrigin.smart) 'Recommended',
        if (item.origin == OfflineOrigin.subscription) 'Series download',
        if (item.played)
          'Watched'
        else if (item.positionMs > 0)
          timecode(item.positionMs),
      ].join(' · '),
      OfflineStatus.queued => waitingForWifi ? 'Waiting for Wi-Fi' : 'Queued',
      OfflineStatus.downloading =>
        '${(item.progress * 100).round()}% of ${bytes(item.sizeBytes)}',
      OfflineStatus.paused => 'Paused at ${(item.progress * 100).round()}%',
      OfflineStatus.failed => item.error ?? 'The download stopped.',
    };
    return NfPanel(
      padding: const EdgeInsets.all(10),
      onTap: item.isFinished
          ? () => getIt<PlaybackService>().playWork(
              getIt<DownloadsService>().workOf(item),
            )
          : null,
      child: Row(
        children: [
          SizedBox(
            width: 56,
            height: 84,
            child: Artwork(
              work: item.work,
              localPath: downloads.localPosterPath(item),
              radius: NfRadii.s,
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Text(
                  item.work.heading,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(_itemTitleSize, weight: 600),
                ),
                if (item.work.isEpisode)
                  Text(
                    [
                      item.work.subtitle,
                      item.work.episodeTitle,
                    ].where((part) => part.isNotEmpty).join(' · '),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: NfType.caption,
                  ),
                const SizedBox(height: 4),
                Text(
                  status,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(
                    12.5,
                    color: item.status == OfflineStatus.failed
                        ? NfColors.danger
                        : NfColors.text2,
                  ),
                ),
                if (item.status == OfflineStatus.downloading ||
                    item.status == OfflineStatus.paused) ...[
                  const SizedBox(height: 6),
                  NfProgressBar(
                    value: item.progress.clamp(0.0, 1.0),
                    height: 3,
                  ),
                ],
              ],
            ),
          ),
          if (item.status == OfflineStatus.downloading)
            NfIconButton(
              icon: PhosphorIconsRegular.pause,
              label: 'Pause',
              size: 40,
              onPressed: () => downloads.pause(item),
            ),
          if (item.status == OfflineStatus.paused)
            NfIconButton(
              icon: PhosphorIconsRegular.play,
              label: 'Resume',
              size: 40,
              onPressed: () => downloads.resume(item),
            ),
          if (item.status == OfflineStatus.failed)
            NfIconButton(
              icon: PhosphorIconsRegular.arrowClockwise,
              label: 'Try again',
              size: 40,
              onPressed: () => getIt<ToastService>().attempt(
                () => downloads.retry(item, null),
              ),
            ),
          if (allowKeep &&
              item.origin == OfflineOrigin.subscription &&
              item.isFinished)
            NfIconButton(
              icon: PhosphorIconsBold.dotsThree,
              label: 'Automatic download options',
              onPressed: () => openSeriesDownloadItemMenu(item),
            )
          else
            NfIconButton(
              icon: PhosphorIconsRegular.trash,
              label: 'Remove download',
              size: 40,
              iconSize: 18,
              color: NfColors.text3,
              onPressed: () async {
                if (item.origin == OfflineOrigin.subscription) {
                  await confirmRemoveSeriesDownload(item);
                  return;
                }
                final confirmed = await confirmAction(
                  title: 'Remove “${item.work.heading}”?',
                  message: item.origin == OfflineOrigin.smart
                      ? 'It may download again if it’s still recommended for you.'
                      : 'It’ll need downloading again to ${OfflineUse.of(item.work.kind).verb} offline.',
                  confirmLabel: 'Remove',
                  danger: true,
                );
                if (!confirmed) return;
                // An audiobook goes whole, every part with it.
                final parts = item.work.kind == 'AUDIO_BOOK'
                    ? downloads.itemsFor(item.work.id)
                    : [item];
                for (final part in parts) {
                  await downloads.remove(part);
                }
              },
            ),
        ],
      ),
    );
  }
}

class _SettingRow extends StatelessWidget {
  const _SettingRow({
    required this.title,
    this.detail,
    this.trailing,
    this.onTap,
  });

  final String title;
  final String? detail;
  final Widget? trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    borderRadius: BorderRadius.circular(NfRadii.s),
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 12, horizontal: 4),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: nfText(15, weight: 550)),
                if (detail != null) ...[
                  const SizedBox(height: 2),
                  Text(detail!, style: NfType.small),
                ],
              ],
            ),
          ),
          if (trailing != null) ...[const SizedBox(width: 12), trailing!],
        ],
      ),
    ),
  );
}

const _budgets = [
  (null, 'No limit'),
  (5 * 1024 * 1024 * 1024, '5 GB'),
  (10 * 1024 * 1024 * 1024, '10 GB'),
  (25 * 1024 * 1024 * 1024, '25 GB'),
  (50 * 1024 * 1024 * 1024, '50 GB'),
  (100 * 1024 * 1024 * 1024, '100 GB'),
];

const _prepareQualities = [
  (null, 'Best it can play'),
  (20000000, 'Up to 20 Mbps'),
  (8000000, 'Up to 8 Mbps'),
  (4000000, 'Up to 4 Mbps'),
];

class DownloadSettingsScreen extends SignalWidget {
  const DownloadSettingsScreen({super.key});

  Future<void> _chooseFolder(DownloadsService downloads) async {
    if (Platform.isAndroid) {
      // Android's app-specific folders need no permission and include SD cards.
      final volumes =
          await getExternalStorageDirectories() ?? const <Directory>[];
      final choice = await pickOption<String>(
        title: 'Save downloads to',
        selected: downloads.targetDirectory.value ?? '',
        options: [
          const NfOption(
            '',
            'This device',
            detail: 'App storage, removed with the app',
          ),
          for (final (index, volume) in volumes.indexed)
            NfOption(
              volume.path,
              index == 0
                  ? 'Shared storage'
                  : 'SD card or USB ${index == 1 ? '' : index}',
              detail: volume.path,
            ),
        ],
      );
      if (choice != null) {
        await downloads.setTargetDirectory(choice.isEmpty ? null : choice);
      }
      return;
    }
    // Desktop only past here, where the picker hands back a `file:` URI.
    final picked = await FilePicker.pickDirectory(
      dialogTitle: 'Save downloads to',
    );
    if (picked != null) await downloads.setTargetDirectory(picked.toFilePath());
  }

  @override
  Widget build(BuildContext context) {
    final downloads = getIt<DownloadsService>();
    final device = getIt<SessionService>().device.value;
    final gutter = context.gutter;
    final budget = device?.downloadBudgetBytes;
    final target = downloads.targetDirectory.value;
    final quality = device?.maxBitrateBps;
    // iOS apps have the one sandbox; there's nothing to choose between.
    final canChooseFolder = !Platform.isIOS;
    return Scaffold(
      appBar: const NfPageBar(title: 'Download settings'),
      body: device == null
          ? const NfState(
              title: 'This device isn’t registered yet',
              message: 'It registers with the server once it’s measured what it can play. Check back in a moment.',
            )
          : ListView(
              padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 32),
              children: [
                Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 640),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        _SettingRow(
                          title: 'Download recommendations',
                          detail: 'Automatically download what you’re likely to watch next. Followed series download independently of this setting.',
                          trailing: Switch(
                            value: device.smartDownloads,
                            onChanged: (value) =>
                                downloads.updateDevice(smartDownloads: value),
                          ),
                        ),
                        _SettingRow(
                          title: 'Wait for Wi-Fi',
                          detail: 'Only download on Wi-Fi or a wired connection. Transfers pause on mobile data and pick up when you’re back.',
                          trailing: Switch(
                            value: device.downloadsWifiOnly,
                            onChanged: (value) =>
                                downloads.updateDevice(wifiOnly: value),
                          ),
                        ),
                        _SettingRow(
                          title: 'Space for automatic downloads',
                          detail:
                              '${budget == null ? 'No limit' : bytes(budget)}\nFollowed series get space before recommendations. Manual downloads and episodes you keep don’t count toward this limit.',
                          trailing: const Icon(
                            PhosphorIconsRegular.caretRight,
                            size: 16,
                            color: NfColors.text3,
                          ),
                          onTap: () async {
                            const noLimit = -1;
                            final choice = await pickOption<int>(
                              title: 'Space for automatic downloads',
                              selected: budget ?? noLimit,
                              options: [
                                for (final (value, label) in _budgets)
                                  NfOption(value ?? noLimit, label),
                              ],
                            );
                            if (choice == null) return;
                            await downloads.updateDevice(
                              budgetBytes: choice == noLimit ? null : choice,
                              clearBudget: choice == noLimit,
                            );
                          },
                        ),
                        if (canChooseFolder)
                          _SettingRow(
                            title: 'Save downloads to',
                            detail: target ?? 'This device',
                            trailing: const Icon(
                              PhosphorIconsRegular.caretRight,
                              size: 16,
                              color: NfColors.text3,
                            ),
                            onTap: () => _chooseFolder(downloads),
                          ),
                        const Divider(height: 28),
                        _SettingRow(
                          title: 'Prepare versions on the server',
                          detail: 'While it’s idle, the server encodes what you’re likely to watch into a version this device plays in hardware. Those stream and download without a live transcode.',
                          trailing: Switch(
                            value: device.smartTranscode,
                            onChanged: (value) =>
                                downloads.updateDevice(smartTranscode: value),
                          ),
                        ),
                        _SettingRow(
                          title: 'Quality of prepared versions',
                          detail: _prepareQualities
                              .firstWhere(
                                (q) => q.$1 == quality,
                                orElse: () => _prepareQualities.first,
                              )
                              .$2,
                          trailing: const Icon(
                            PhosphorIconsRegular.caretRight,
                            size: 16,
                            color: NfColors.text3,
                          ),
                          onTap: () async {
                            const best = -1;
                            final choice = await pickOption<int>(
                              title: 'Quality of prepared versions',
                              selected: quality ?? best,
                              options: [
                                for (final (value, label) in _prepareQualities)
                                  NfOption(value ?? best, label),
                              ],
                            );
                            if (choice == null) return;
                            await downloads.updateDevice(
                              maxBitrateBps: choice == best ? null : choice,
                              clearBitrate: choice == best,
                            );
                          },
                        ),
                        const SizedBox(height: 16),
                        Text(
                          'NoFlex checks for new episodes and removes eligible automatic copies while the app is running. Queued transfers can continue in the background.',
                          style: NfType.caption,
                        ),
                      ],
                    ),
                  ),
                ),
              ],
            ),
    );
  }
}

/// The app without the server: what's downloaded, and a way back.
/// With the server away from the start: downloads, and the music on the
/// device, which plays here as anywhere.
class OfflineShell extends StatefulWidget {
  const OfflineShell({super.key});

  @override
  State<OfflineShell> createState() => _OfflineShellState();
}

class _OfflineShellState extends State<OfflineShell> {
  final _music = signal(false);

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      child: SignalBuilder(
        builder: (context) {
          // Without music kept, there's only Downloads to show.
          if (getIt<DownloadsService>().music.value.sources.isEmpty) {
            return const DownloadsScreen(offline: true);
          }
          return Column(
            children: [
              Padding(
                padding: EdgeInsets.fromLTRB(
                  context.gutter,
                  8,
                  context.gutter,
                  0,
                ),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    NfChip(
                      'Downloads',
                      size: NfChipSize.regular,
                      selected: !_music.value,
                      onTap: () => _music.value = false,
                    ),
                    NfChip(
                      'Music',
                      icon: PhosphorIconsRegular.musicNotes,
                      size: NfChipSize.regular,
                      selected: _music.value,
                      onTap: () => _music.value = true,
                    ),
                  ],
                ),
              ),
              Expanded(
                child: _music.value
                    ? const OfflineMusicView()
                    : const DownloadsScreen(offline: true),
              ),
              if (getIt.isRegistered<MusicService>()) const MusicBar(),
            ],
          );
        },
      ),
    ),
  );
}

class OfflineServerBanner extends StatelessWidget {
  const OfflineServerBanner({super.key, this.alignment = WrapAlignment.center});

  final WrapAlignment alignment;

  @override
  Widget build(BuildContext context) => Wrap(
    alignment: alignment,
    crossAxisAlignment: WrapCrossAlignment.center,
    spacing: 16,
    runSpacing: 8,
    children: [
      Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const Icon(
            PhosphorIconsRegular.cloudSlash,
            size: 18,
            color: NfColors.warning,
          ),
          const SizedBox(width: 10),
          Flexible(
            child: Text(
              'Can’t reach your server. Your downloads still open.',
              style: nfText(13.5),
            ),
          ),
        ],
      ),
      Wrap(
        alignment: alignment,
        spacing: 8,
        runSpacing: 8,
        children: [
          NfButton(
            label: 'Retry',
            size: NfButtonSize.small,
            style: NfButtonStyle.primary,
            onPressed: () => unawaited(getIt<SessionService>().start()),
          ),
          NfButton(
            label: 'Change server',
            size: NfButtonSize.small,
            style: NfButtonStyle.ghost,
            onPressed: () => unawaited(changeServer()),
          ),
        ],
      ),
    ],
  );
}
