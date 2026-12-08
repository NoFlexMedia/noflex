// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin.data.gql.dart';
import '../../graphql/queries/__generated__/admin_active_streams.req.gql.dart';
import '../../graphql/queries/__generated__/admin_active_streams_updates.req.gql.dart';
import '../../graphql/queries/__generated__/refetch_all_segments.req.gql.dart';
import '../../graphql/queries/__generated__/segment_settings.req.gql.dart';
import '../../graphql/queries/__generated__/set_segment_settings.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/segment_settings_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/admin_stream_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/stream_summary_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/user_avatar.dart';
import '../account/account_widgets.dart';
import '../detail/work_detail_screen.dart';
import 'admin_controller.dart';
import 'admin_format.dart';
import 'admin_widgets.dart';

typedef _Stream = GAdminStreamFields;

/// Every playback in progress, as it changes.
LiveQuery<List<GAdminStreamFields>> activeStreams(
  GraphqlService graphql, {
  required Duration every,
}) => LiveQuery(
  graphql,
  feeds: [
    LiveFeed.of(
      GAdminActiveStreamsUpdatesReq(
        (b) => b..fetchPolicy = FetchPolicy.NoCache,
      ),
      (_, data) => data.activeStreams.toList(),
    ),
  ],
  fetch: () async => (await graphql.run(
    GAdminActiveStreamsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
  )).activeStreams.toList(),
  every: (_) => every,
);

const _plans = {
  'DIRECT_PLAY': 'Direct play',
  'REMUX': 'Remux',
  'TRANSCODE_AUDIO': 'Audio transcode',
  'TRANSCODE_VIDEO': 'Video transcode',
  'TRANSCODE': 'Full transcode',
};

ChipTone _planTone(GPlaybackPlanKind plan) =>
    plan == GPlaybackPlanKind.DIRECT_PLAY
    ? ChipTone.success
    : plan == GPlaybackPlanKind.REMUX
    ? ChipTone.neutral
    : ChipTone.progress;

String _video(GStreamSummaryFields summary) {
  final codec = summary.videoCodec;
  if (codec == null) return '—';
  final profile = profileName(summary.videoProfile?.name);
  final level = summary.videoLevel;
  final depth = summary.bitDepth;
  return [
    codecLabel(codec.name),
    if (profile.isNotEmpty) ' $profile',
    if (level != null && level > 0) ' @$level',
    if (depth != null && depth > 0) ' · $depth-bit',
  ].join();
}

String _audio(GStreamSummaryFields summary) {
  final codec = summary.audioCodec;
  if (codec == null) return '—';
  final channels = channelsLabel(summary.audioChannels);
  return channels.isEmpty
      ? codec.toUpperCase()
      : '${codec.toUpperCase()} $channels';
}

class PlaybackSection extends StatefulWidget {
  const PlaybackSection({super.key, required this.controller});
  final AdminController controller;

  @override
  State<PlaybackSection> createState() => _PlaybackSectionState();
}

class _PlaybackSectionState extends State<PlaybackSection> {
  late final LiveQuery<List<_Stream>> _streams;

  @override
  void initState() {
    super.initState();
    _streams = activeStreams(
      getIt<GraphqlService>(),
      every: const Duration(seconds: 3),
    );
  }

  @override
  void dispose() {
    _streams.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final data = _streams.data.value;
      final list = data ?? const <_Stream>[];
      final direct = list
          .where((s) => s.decision.route == GPlaybackRouteKind.DIRECT)
          .length;
      final transcoding = list
          .where((s) => s.decision.route == GPlaybackRouteKind.TRANSCODE)
          .length;
      final hardware = list.where((s) => s.decision.hardware).length;
      return AdminStack(
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              NfChip('${list.length} active'),
              NfChip('$direct direct', tone: ChipTone.success),
              NfChip('$transcoding transcoding', tone: ChipTone.progress),
              NfChip('$hardware on hardware', tone: ChipTone.neutral),
              Text(
                _streams.polling.value ? 'Refreshes every 3 s' : 'Live',
                style: NfType.caption,
              ),
            ],
          ),
          if (_streams.waiting.value)
            const NfSkeletonRows()
          else if (data == null)
            NfState.error(
              title: 'Couldn’t read active streams',
              message: _streams.error.value?.toString(),
              retry: _streams.refetch,
            )
          else if (list.isEmpty)
            const NfState(
              icon: PhosphorIconsRegular.play,
              title: 'Nothing is playing',
              message: 'Streams appear here the moment someone presses play — with the direct-play decision, the reasons behind a transcode, and ffmpeg’s live progress.',
            )
          else
            AdminColumns(
              minWidth: 480,
              children: [for (final stream in list) _StreamCard(stream)],
            ),
          MarkerSettings(controller: widget.controller),
        ],
      );
    },
  );
}

/// Where intros, recaps and credits come from: marker providers, the
/// server's own detection, and how often providers are asked again.
class MarkerSettings extends StatefulWidget {
  const MarkerSettings({
    super.key,
    required this.controller,
    this.framed = true,
  });
  final AdminController controller;

  /// Off inside something framed already.
  final bool framed;

  @override
  State<MarkerSettings> createState() => _MarkerSettingsState();
}

class _MarkerSettingsState extends State<MarkerSettings> {
  final _loaded = signal(false);
  final _error = signal<String?>(null);
  final _remote = signal(true);
  final _detection = signal(GLocalDetection.FALLBACK);
  final _found = TextEditingController();
  final _unknown = TextEditingController();
  final _saving = signal(false);
  final _refetching = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _found.dispose();
    _unknown.dispose();
    super.dispose();
  }

  void _show(GSegmentSettingsFields settings) {
    _found.text = '${settings.refreshFoundDays}';
    _unknown.text = '${settings.refreshUnknownDays}';
    batch(() {
      _remote.value = settings.remote;
      _detection.value = settings.localDetection;
      _loaded.value = true;
    });
  }

  Future<void> _load() async {
    _error.value = null;
    try {
      final data = await getIt<GraphqlService>().run(
        GSegmentSettingsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (mounted) _show(data.segmentSettings);
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  static int _days(String text, int fallback) {
    final value = int.tryParse(text.trim()) ?? fallback;
    return value < 1 ? 1 : value;
  }

  Future<void> _save() async {
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetSegmentSettingsReq(
          (b) => b.vars.input
            ..remote = _remote.value
            ..localDetection = _detection.value
            ..refreshFoundDays = _days(_found.text, 30)
            ..refreshUnknownDays = _days(_unknown.text, 7),
        ),
      ),
      success: 'Marker settings saved',
    );
    if (!mounted) return;
    _saving.value = false;
    if (data != null) _show(data.setSegmentSettings);
  }

  Future<void> _refetchAll() async {
    _refetching.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(GRefetchAllSegmentsReq()),
    );
    if (!mounted) return;
    _refetching.value = false;
    if (data == null) return;
    final due = data.refetchAllSegments;
    getIt<ToastService>().show(
      due > 0
          ? 'Asking about $due films and episodes again, in the background'
          : 'Nothing to ask about yet',
      kind: ToastKind.success,
    );
  }

  @override
  Widget build(BuildContext context) => AccountPanel(
    bare: !widget.framed,
    icon: PhosphorIconsRegular.fastForward,
    title: 'Skip markers',
    detail: 'Where intros, recaps and credits come from. Providers time them on releases of the same runtime; the server finds them itself by comparing episodes.',
    child: SignalBuilder(
      builder: (context) {
        if (!_loaded.value) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Marker settings didn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return const NfSkeletonRows(count: 3, height: 34);
        }
        final detection = _detection.value;
        final remote = _remote.value;
        final providers = [
          for (final plugin
              in widget.controller.admin.data.value?.plugins ??
                  const <GAdminData_plugins>[])
            if (plugin.hooks.contains(GHookKind.SEGMENTS)) plugin.displayName,
        ];
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            AccountToggle(
              title: 'Ask marker providers',
              detail: providers.isEmpty
                  ? 'No marker plugin is loaded, so only the server’s own detection finds them.'
                  : '${listPhrase(providers, last: 'and')} ${providers.length == 1 ? 'is' : 'are'} asked about every film and episode, and their markers outrank what the server finds.',
              value: remote,
              onChanged: (value) => _remote.value = value,
            ),
            const SizedBox(height: 12),
            Text(
              'The server’s own detection',
              style: nfText(14.5, weight: 550),
            ),
            const SizedBox(height: 8),
            AdminSegments<GLocalDetection>(
              items: const [
                (GLocalDetection.ALWAYS, 'Always'),
                (GLocalDetection.FALLBACK, 'When providers have none'),
                (GLocalDetection.OFF, 'Off'),
              ],
              value: detection,
              onChanged: (value) => _detection.value = value,
            ),
            FieldNote(switch (detection) {
              GLocalDetection.ALWAYS =>
                'Runs for everything; a provider’s markers still win.',
              GLocalDetection.FALLBACK =>
                'Saves the work where a provider already has markers.',
              _ => 'Only providers’ markers and ones set by hand.',
            }),
            const SizedBox(height: 12),
            Opacity(
              opacity: remote ? 1 : 0.5,
              child: IgnorePointer(
                ignoring: !remote,
                child: AdminColumns(
                  minWidth: 180,
                  gap: 10,
                  children: [
                    NfField(
                      controller: _found,
                      label: 'Ask again after, when found',
                      hint: 'Days',
                      keyboardType: TextInputType.number,
                    ),
                    NfField(
                      controller: _unknown,
                      label: 'Ask again after, when unknown',
                      hint: 'Days',
                      keyboardType: TextInputType.number,
                    ),
                  ],
                ),
              ),
            ),
            const FieldNote('In days.'),
            const SizedBox(height: 14),
            Wrap(
              alignment: WrapAlignment.end,
              spacing: 10,
              runSpacing: 10,
              children: [
                NfButton(
                  label: 'Ask about everything again',
                  style: NfButtonStyle.ghost,
                  busy: _refetching.value,
                  icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
                  onPressed: remote ? () => unawaited(_refetchAll()) : null,
                ),
                NfButton(
                  label: 'Save',
                  style: NfButtonStyle.primary,
                  busy: _saving.value,
                  onPressed: () => unawaited(_save()),
                ),
              ],
            ),
          ],
        );
      },
    ),
  );
}

class _StreamCard extends StatelessWidget {
  const _StreamCard(this.stream);
  final _Stream stream;

  @override
  Widget build(BuildContext context) {
    final decision = stream.decision;
    final work = stream.work;
    final job = stream.transcode;
    final runtime = work?.runtimeMs;
    final position = stream.positionMs;
    final idle =
        DateTime.now().difference(stream.lastActiveAt) >
        const Duration(minutes: 1);
    final name = stream.user.name;
    final isTranscode = decision.route == GPlaybackRouteKind.TRANSCODE;
    final title =
        work?.title ??
        (stream.channelId != null ? 'Live TV channel' : 'Unknown title');
    return NfPanel(
      padding: const EdgeInsets.all(16),
      child: AdminStack(
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              UserAvatar(name: name, avatarUrl: stream.user.avatarUrl),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    InkWell(
                      onTap: work == null
                          ? null
                          : () => getIt<NavService>().push(
                              WorkDetailScreen(
                                workId: work.parentId ?? work.id,
                              ),
                            ),
                      child: Text(
                        work?.year == null ? title : '$title (${work!.year})',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(15, weight: 650),
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text.rich(
                      TextSpan(
                        style: NfType.caption,
                        children: [
                          TextSpan(
                            text: [
                              name,
                              if (stream.device != null) stream.device!,
                              'started ${relative(stream.startedAt)}',
                            ].join(' · '),
                          ),
                          if (idle)
                            TextSpan(
                              text: ' · idle ${relative(stream.lastActiveAt)}',
                              style: nfText(12, color: NfColors.warning),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              NfChip(
                _plans[decision.plan.name] ?? titleCase(decision.plan.name),
                tone: _planTone(decision.plan),
              ),
              if (isTranscode)
                NfChip(
                  decision.hardware ? 'Hardware' : 'Software',
                  tone: decision.hardware
                      ? ChipTone.progress
                      : ChipTone.neutral,
                ),
              if (decision.tonemap)
                const NfChip('Tonemap', tone: ChipTone.warning),
            ],
          ),
          Row(
            children: [
              Text(
                position == null ? '—' : timecode(position),
                style: nfText(
                  12.5,
                  color: NfColors.text2,
                  features: NfType.tabular,
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Meter(
                  pct: runtime != null && runtime > 0
                      ? ratio(position, runtime)
                      : 0,
                  thin: true,
                  warn: 101,
                  bad: 101,
                  label: 'Playback position',
                ),
              ),
              const SizedBox(width: 10),
              Text(
                runtime == null || runtime == 0 ? '' : timecode(runtime),
                style: nfText(
                  12.5,
                  color: NfColors.text3,
                  features: NfType.tabular,
                ),
              ),
            ],
          ),
          if (decision.reasons.isNotEmpty)
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final reason in decision.reasons)
                  Tooltip(
                    message: reason.code.name,
                    child: NfChip(reason.description, look: NfChipLook.outline),
                  ),
              ],
            ),
          _Comparison(decision: decision),
          if (isTranscode)
            Facts([
              Fact('Video encoder', decision.encoder ?? '—', mono: true),
              Fact('Audio encoder', decision.audioEncoder ?? '—', mono: true),
              if (job != null) ...[
                Fact(
                  'Job',
                  job.status,
                  child: NfChip(
                    job.status,
                    tone: job.status == 'running'
                        ? ChipTone.success
                        : job.status == 'failed'
                        ? ChipTone.danger
                        : ChipTone.neutral,
                  ),
                ),
                Fact(
                  'Speed',
                  job.speed == null ? '—' : '${job.speed!.toStringAsFixed(2)}×',
                  color: (job.speed ?? 1) < 1 ? NfColors.warning : null,
                ),
                Fact(
                  'Frame rate',
                  job.fps == null ? '—' : '${job.fps!.toStringAsFixed(0)} fps',
                ),
                Fact(
                  'Encoded to',
                  job.outTimeMs == null ? '—' : timecode(job.outTimeMs!),
                ),
                Fact('Job id', job.jobId, mono: true, full: true),
              ],
            ]),
          if (job?.error != null) Notice(job!.error!),
        ],
      ),
    );
  }
}

class _Comparison extends StatelessWidget {
  const _Comparison({required this.decision});
  final GAdminStreamFields_decision decision;

  @override
  Widget build(BuildContext context) {
    final source = decision.source;
    final target = decision.target;
    final rows = <(String, String, String)>[
      ('Container', source.container ?? '—', target.container ?? '—'),
      (
        'Video',
        _video(source),
        decision.encoder == 'copy'
            ? '${_video(target)} (copy)'
            : _video(target),
      ),
      (
        'Resolution',
        resolutionLabel(source.width, source.height),
        resolutionLabel(target.width, target.height),
      ),
      (
        'Range',
        rangeLabel(source.videoRange?.name),
        decision.tonemap
            ? '${rangeLabel(target.videoRange?.name)} (tonemapped)'
            : rangeLabel(target.videoRange?.name),
      ),
      (
        'Audio',
        _audio(source),
        decision.audioEncoder == 'copy'
            ? '${_audio(target)} (copy)'
            : _audio(target),
      ),
      ('Bitrate', bitrate(source.bitrateBps), bitrate(target.bitrateBps)),
    ];
    return AdminTable(
      minWidth: 0,
      columns: const [
        AdminCol(''),
        AdminCol('Source', flex: true),
        AdminCol('Delivered', flex: true),
      ],
      rows: [
        for (final (label, from, to) in rows)
          [
            Text(
              label.toUpperCase(),
              style: nfText(
                10,
                weight: 600,
                color: NfColors.text3,
                letterSpacing: 1,
              ),
            ),
            cellText(from),
            cellText(
              to,
              strong: from != to && to != '—',
              color: from != to && to != '—' ? NfColors.accent : null,
            ),
          ],
      ],
    );
  }
}
