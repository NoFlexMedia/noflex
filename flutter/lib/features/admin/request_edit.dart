// SPDX-License-Identifier: AGPL-3.0-only
//
// An administrator changing a request, in any status, and approving or
// reopening one with changes: one form for both, sending only what changed.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/acquisition_connections.req.gql.dart';
import '../../graphql/queries/__generated__/approve_media_request.req.gql.dart';
import '../../graphql/queries/__generated__/media_request_edit.req.gql.dart';
import '../../graphql/queries/__generated__/update_media_request.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/acquisition_connection_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/request_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../discover/requests.dart';
import '../discover/season_picker.dart';
import 'acquisition_options.dart';
import 'admin_widgets.dart';

typedef _Connection = GAcquisitionConnectionFields;

/// A connection as a select names it: `plugin/connection`.
String connectionKey(GAcquisitionConnectionFields connection) =>
    '${connection.pluginId}/${connection.connectionId}';

/// A request as the form holds it. [target] is a [connectionKey], or empty
/// for wherever the routes send it.
@immutable
class RequestDraft {
  const RequestDraft({
    required this.quality,
    this.allSeasons = true,
    this.seasons = const [],
    this.monitorFuture = false,
    this.target = '',
    this.options = const {},
    this.searchNow,
  });

  final GRequestQuality quality;
  final bool allSeasons;

  /// Counts only while [allSeasons] is off.
  final List<int> seasons;
  final bool monitorFuture;
  final String target;

  /// The connection's own options, which name things on it.
  final OptionValues options;
  final bool? searchNow;

  /// Seasons as the API takes them: empty for the whole series.
  List<int> get wanted => allSeasons ? const [] : ([...seasons]..sort());

  /// Whether it can be sent: a series asks for at least one season.
  bool valid({required bool series}) =>
      !series || allSeasons || seasons.isNotEmpty;

  bool _sameOptions(RequestDraft other) =>
      sameOptions(options, other.options) && searchNow == other.searchNow;

  /// What changed since [before], or null for nothing. The options go whole,
  /// as the API replaces them all; the target goes only when it moved, so a
  /// new quality alone lets the routes choose again.
  GMediaRequestChangesInput? changesSince(
    RequestDraft before, {
    required bool series,
  }) {
    final b = GMediaRequestChangesInputBuilder();
    var changed = false;
    if (quality != before.quality) {
      b.quality = quality;
      changed = true;
    }
    if (series) {
      if (!listEquals(wanted, before.wanted)) {
        b.seasons = ListBuilder(wanted);
        changed = true;
      }
      if (monitorFuture != before.monitorFuture) {
        b.monitorFuture = monitorFuture;
        changed = true;
      }
    }
    if (target != before.target) {
      final slash = target.indexOf('/');
      b.target
        ..pluginId = slash < 0 ? null : target.substring(0, slash)
        ..connectionId = slash < 0 ? null : target.substring(slash + 1);
      changed = true;
    }
    if (!_sameOptions(before)) {
      b.options
        ..Gvalues = optionInputs(options)
        ..searchNow = searchNow;
      changed = true;
    }
    return changed ? b.build() : null;
  }
}

String qualityName(GRequestQuality quality) =>
    quality == GRequestQuality.UHD ? '4K' : 'Standard';

/// Change [request], or with [approve] approve it with any changes: a pending
/// one, or a rejected or cancelled one, which reopens.
Future<void> openRequestEdit(GRequestFields request, {bool approve = false}) =>
    getIt<NavService>().openSheet<void>(
      (_) => _EditSheet(request: request, approve: approve),
    );

class _EditSheet extends StatefulWidget {
  const _EditSheet({required this.request, required this.approve});
  final GRequestFields request;
  final bool approve;

  @override
  State<_EditSheet> createState() => _EditSheetState();
}

class _EditSheetState extends State<_EditSheet> {
  final _note = TextEditingController();
  final _noted = signal(false);
  final _before = signal<RequestDraft?>(null);
  final _error = signal<String?>(null);
  final _seasonChoices = signal<List<SeasonChoice>>(const []);
  final _connections = signal<List<_Connection>?>(null);

  /// The plugin it's with now, by name while it's loaded.
  final _placeName = signal<String?>(null);
  final _saving = signal(false);

  final _quality = signal(GRequestQuality.STANDARD);
  final _all = signal(true);
  final _picked = signal<List<int>>(const []);
  final _future = signal(false);
  final _target = signal('');
  final _options = signal<OptionValues>(const {});

  /// Whether the service was picked here, rather than following the quality.
  var _servicePicked = false;

  GRequestFields get _request => widget.request;
  bool get _series => _request.kind == GWorkKind.SERIES;
  bool get _closed => const {
    GRequestStatus.REJECTED,
    GRequestStatus.CANCELLED,
  }.contains(_request.status);

  late final _draft = computed(() {
    final before = _before.value;
    if (before == null) return null;
    return RequestDraft(
      quality: _quality.value,
      allSeasons: _all.value,
      seasons: _picked.value,
      monitorFuture: _future.value,
      target: _target.value,
      options: _options.value,
      searchNow: before.searchNow,
    );
  });

  late final _changes = computed(() {
    final (before, draft) = (_before.value, _draft.value);
    if (before == null || draft == null) return null;
    return draft.changesSince(before, series: _series);
  });

  late final _valid = computed(
    () => _draft.value?.valid(series: _series) ?? true,
  );

  /// Connections that could take it; one that can't be reached only while
  /// it's the one it's on, as moving there would be refused.
  late final _services = computed(() {
    final current = _before.value?.target;
    return [
      for (final c in _connections.value ?? const <_Connection>[])
        if (c.kinds.contains(_request.kind) &&
            (c.error == null || connectionKey(c) == current))
          c,
    ];
  });

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _note.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    _error.value = null;
    final graphql = getIt<GraphqlService>();
    // Without the services it can still be changed in every other way.
    final connections = graphql
        .run(
          GAcquisitionConnectionsReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NoCache
              ..vars.fresh = false,
          ),
        )
        .then<List<_Connection>?>(
          (data) => data.acquisitionConnections.toList(),
          onError: (Object _) => null,
        );
    try {
      final data = await graphql.run(
        GMediaRequestEditReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.id = _request.id,
        ),
      );
      final services = await connections;
      if (!mounted) return;
      final r = data.mediaRequest;
      if (r == null) {
        _error.value = 'It was deleted.';
        return;
      }
      final options = r.options;
      final acquisition = r.acquisition;
      final seasons = r.seasons.toList()..sort();
      final before = RequestDraft(
        quality: r.quality,
        allSeasons: seasons.isEmpty,
        seasons: seasons,
        monitorFuture: r.monitorFuture,
        target: acquisition == null
            ? ''
            : '${acquisition.pluginId}/${acquisition.connectionId ?? ''}',
        options: {
          for (final option in [...?options?.Gvalues])
            if (option.Gvalues.isNotEmpty) option.key: option.Gvalues.toList(),
        },
        searchNow: options?.searchNow,
      );
      final listed = r.seasonChoices.map(SeasonChoice.of).toList();
      // Seasons it asks for that the catalogue doesn't list stay pickable.
      final missing = [
        for (final number in seasons)
          if (!listed.any((s) => s.number == number))
            SeasonChoice(number: number),
      ];
      batch(() {
        _seasonChoices.value = listedSeasons([...listed, ...missing])
          ..sort((a, b) => a.number.compareTo(b.number));
        _connections.value = services;
        _placeName.value = acquisition?.pluginName ?? acquisition?.pluginId;
        _restore(before);
        _before.value = before;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  /// Puts the form back to [before]'s values.
  void _restore(RequestDraft before) => batch(() {
    _quality.value = before.quality;
    _all.value = before.allSeasons;
    _picked.value = before.seasons;
    _future.value = before.monitorFuture;
    _restoreService(before);
  });

  void _restoreService(RequestDraft before) => batch(() {
    _target.value = before.target;
    _options.value = before.options;
  });

  /// A connection's options name things on it alone.
  void _clearChoices() => _options.value = const {};

  _Connection? get _connection => _services.value
      .where((c) => connectionKey(c) == _target.value)
      .firstOrNull;

  OptionScope get _scope =>
      (kinds: [_request.kind], uhd: _quality.value == GRequestQuality.UHD);

  void _setQuality(GRequestQuality quality) {
    final before = _before.value!;
    batch(() {
      _quality.value = quality;
      if (_servicePicked) {
        // What's offered for 4K and for standard may differ.
        if (_connection case final connection?) {
          _options.value = settleOptions(
            connection.options.toList(),
            _options.value,
            _scope,
          );
        }
        return;
      }
      // A 4K request usually belongs on another server, so the routes choose
      // again, as the server does when only the quality changes.
      if (quality == before.quality || before.target.isEmpty) {
        _restoreService(before);
      } else {
        _target.value = '';
        _clearChoices();
      }
    });
  }

  void _setService(String target) {
    final before = _before.value!;
    _servicePicked = true;
    batch(() {
      if (target == before.target) {
        _restoreService(before);
      } else {
        _target.value = target;
        _clearChoices();
      }
    });
  }

  Future<void> _submit() async {
    final request = _request;
    final changes = _changes.value;
    final note = _note.text.trim();
    final graphql = getIt<GraphqlService>();
    final toasts = getIt<ToastService>();
    _saving.value = true;
    final GRequestFields? saved;
    final bool merged;
    if (widget.approve) {
      final data = await toasts.attempt(
        () => graphql.run(
          GApproveMediaRequestReq((b) {
            b.vars
              ..id = request.id
              ..note = note.isEmpty ? null : note;
            if (changes != null) b.vars.changes = changes.toBuilder();
          }),
        ),
      );
      saved = data?.approveMediaRequest;
      // Reopening a duplicate of an open request hands back that one.
      merged = saved != null && saved.id != request.id;
    } else {
      final data = await toasts.attempt(
        () => graphql.run(
          GUpdateMediaRequestReq(
            (b) => b.vars
              ..id = request.id
              ..changes = (changes ?? GMediaRequestChangesInput()).toBuilder()
              ..note = note.isEmpty ? null : note,
          ),
        ),
      );
      saved = data?.updateMediaRequest.request;
      merged = data?.updateMediaRequest.merged ?? false;
    }
    if (saved != null) getIt<RequestsService>().note(saved);
    if (!mounted) return;
    _saving.value = false;
    if (saved == null) return;
    toasts.show(
      merged
          ? 'It joined the open ${qualityName(saved.quality)} request for ${request.title}'
          : !widget.approve
          ? 'Changed the request for ${request.title}'
          : _closed
          ? 'Reopened ${request.title}'
          : 'Approved ${request.title}',
      kind: ToastKind.success,
    );
    Navigator.of(context).pop();
  }

  String get _description {
    if (widget.approve) {
      return _closed
          ? 'It opens again and goes to a service, with anything you change here.'
          : 'Change anything first, or approve it as it is.';
    }
    return switch (_request.status) {
      GRequestStatus.PENDING => 'It still waits for approval.',
      GRequestStatus.REJECTED ||
      GRequestStatus.CANCELLED => 'It stays closed until it’s approved.',
      GRequestStatus.AVAILABLE =>
        'Asking for more, or for 4K, sends it back to the service.',
      _ => 'Its service hears of the change at once.',
    };
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final approve = widget.approve;
      final changed = _changes.value != null;
      final ready = _valid.value && !_saving.value;
      final String label;
      if (approve) {
        label = _closed
            ? (changed ? 'Reopen with changes' : 'Reopen')
            : (changed ? 'Approve with changes' : 'Approve');
      } else {
        label = 'Save changes';
      }
      return AdminSheet(
        title: approve
            ? '${_closed ? 'Reopen' : 'Approve'} ${_request.title}'
            : 'Edit the request for ${_request.title}',
        description: _description,
        footer: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: label,
            style: NfButtonStyle.primary,
            busy: _saving.value,
            // Approving needn't wait for the form: it goes as it is.
            onPressed: ready && (approve || changed || _noted.value)
                ? () => unawaited(_submit())
                : null,
          ),
        ],
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            ..._fields(),
            const SizedBox(height: 14),
            NfField(
              controller: _note,
              label: 'Note',
              hint: 'Optional — the requester sees this',
              maxLines: 3,
              textCapitalization: TextCapitalization.sentences,
              onChanged: (text) => _noted.value = text.trim().isNotEmpty,
            ),
          ],
        ),
      );
    },
  );

  List<Widget> _fields() {
    if (_error.value case final error?) {
      return [
        NfState.error(
          title: 'The request didn’t load',
          message: widget.approve
              ? '$error You can still approve it as it is.'
              : error,
          retry: () => unawaited(_load()),
        ),
      ];
    }
    if (_before.value == null) {
      return [
        const NfSkeleton(width: 140, height: 34, radius: NfRadii.pill),
        if (_series)
          for (var i = 0; i < 3; i++) ...[
            const SizedBox(height: 10),
            const NfSkeleton(height: 22, radius: NfRadii.xs),
          ],
        const SizedBox(height: 18),
        const NfSkeleton(height: 46),
      ];
    }
    return [
      Text('Quality', style: nfText(13, weight: 600, color: NfColors.text2)),
      const SizedBox(height: 8),
      AdminSegments<GRequestQuality>(
        items: const [
          (GRequestQuality.STANDARD, 'Standard'),
          (GRequestQuality.UHD, '4K'),
        ],
        value: _quality.value,
        onChanged: _setQuality,
      ),
      if (_series) ...[
        const SizedBox(height: 18),
        SeasonPicker(
          seasons: _seasonChoices.value,
          all: _all.value,
          picked: _picked.value,
          future: _future.value,
          onSeasons: (all, picked) => batch(() {
            _all.value = all;
            _picked.value = picked;
          }),
          onFuture: (value) => _future.value = value,
        ),
      ],
      const SizedBox(height: 18),
      ..._service(),
    ];
  }

  List<Widget> _service() {
    final connections = _connections.value;
    if (connections == null) {
      return const [
        Notice(
          'The services didn’t answer, so where it goes can’t be changed now.',
          warn: true,
        ),
      ];
    }
    final services = _services.value;
    final target = _target.value;
    final connection = services
        .where((c) => connectionKey(c) == target)
        .firstOrNull;
    final before = _before.value!;
    return [
      const FormHeading('Send to'),
      AdminSelect<String>(
        label: 'Service',
        options: [
          const NfOption('', 'As the routes decide'),
          for (final c in services)
            NfOption(
              connectionKey(c),
              c.name,
              detail: c.error != null
                  ? 'Can’t be reached'
                  : '${c.pluginName}${offers4K(c) ? ' · 4K' : ''}',
            ),
          // Where it is now, even once that connection is gone.
          if (before.target.isNotEmpty &&
              !services.any((c) => connectionKey(c) == before.target))
            NfOption(
              before.target,
              _placeName.value ?? before.target.split('/').first,
              detail: 'Not connected',
            ),
        ],
        value: target,
        onChanged: _setService,
      ),
      if (target.isEmpty)
        const FieldNote('The first route that fits takes it.')
      else if (connection?.error != null)
        const FieldNote(
          'It can’t be reached right now, so there’s nothing to choose from.',
        ),
      if (connection != null && connection.options.isNotEmpty) ...[
        const SizedBox(height: 12),
        AcquisitionOptionsForm(
          fields: connection.options.toList(),
          values: _options.value,
          scope: _scope,
          onChanged: (values) => _options.value = values,
        ),
      ],
    ];
  }
}
