// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the server's models run: the GPUs and NPUs it found, the accelerator
// packs that let ONNX Runtime drive them, and each kind of model's device.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin_inference.data.gql.dart';
import '../../graphql/queries/__generated__/admin_inference.req.gql.dart';
import '../../graphql/queries/__generated__/cancel_accelerator_pack_install.req.gql.dart';
import '../../graphql/queries/__generated__/install_accelerator_pack.req.gql.dart';
import '../../graphql/queries/__generated__/remove_accelerator_pack.req.gql.dart';
import '../../graphql/queries/__generated__/set_inference_device.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import 'admin_format.dart';
import 'admin_widgets.dart';

typedef InferenceInfo = GAdminInferenceData_inference;
typedef InferenceHardware = GAdminInferenceData_inference_hardware;
typedef AcceleratorPack = GAdminInferenceData_inference_packs;
typedef InferenceWorkload = GAdminInferenceData_inference_workloads;

String deviceLabel(GInferenceDevice device) => switch (device) {
  GInferenceDevice.GPU => 'GPU',
  GInferenceDevice.NPU => 'NPU',
  GInferenceDevice.AUTO => 'Auto',
  _ => 'CPU',
};

/// "24 GB" rather than [size]'s "24.0 GB".
String _gigabytes(int bytes) => size(bytes).replaceFirst('.0 ', ' ');

bool _packMoving(AcceleratorPack pack) =>
    pack.state == GAcceleratorState.DOWNLOADING ||
    pack.state == GAcceleratorState.UNPACKING;

/// What [AccelerationView] asks of whatever holds the server's answer.
abstract interface class AccelerationActions {
  /// Packs with an install, cancel or removal in flight.
  ReadonlySignal<Set<String>> get busyPacks;

  /// Workloads whose device is being saved.
  ReadonlySignal<Set<String>> get savingWorkloads;

  void install(AcceleratorPack pack);
  void cancel(AcceleratorPack pack);
  void remove(AcceleratorPack pack);

  /// Null goes back to the workload's default.
  void setDevice(InferenceWorkload workload, GInferenceDevice? device);
}

class AccelerationSection extends StatefulWidget {
  const AccelerationSection({super.key});

  @override
  State<AccelerationSection> createState() => _AccelerationSectionState();
}

class _AccelerationSectionState extends State<AccelerationSection> {
  final _inference = InferenceController();

  @override
  void dispose() {
    _inference.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final query = _inference.query;
      if (query.waiting.value) return const NfSkeletonRows(count: 3);
      final info = query.data.value?.inference;
      if (info == null) {
        return NfState.error(
          title: 'Couldn’t read where models run',
          message: query.error.value?.toString(),
          retry: query.refetch,
        );
      }
      return AccelerationView(info: info, actions: _inference);
    },
  );
}

/// The server's answer to `inference` and what can be done about it: packs
/// installed and removed, workloads moved. Asking loads ONNX Runtime on the
/// server, so only what's about exactly that makes one.
class InferenceController implements AccelerationActions {
  InferenceController() {
    _stopFollowing = effect(() {
      final packs = query.data.value?.inference.packs;
      untracked(() => _follow(packs?.any(_packMoving) ?? false));
    });
  }

  final query = Query(
    getIt<GraphqlService>().client,
    GAdminInferenceReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
  );
  late final void Function() _stopFollowing;
  Poller? _poll;
  var _closed = false;

  @override
  final Signal<Set<String>> busyPacks = signal(const {});
  @override
  final Signal<Set<String>> savingWorkloads = signal(const {});

  /// Nothing pushes a download's progress, and the server cuts every request
  /// at 10 s, so a running install is polled rather than awaited.
  void _follow(bool moving) {
    if (moving) {
      _poll ??= Poller(query.refetch, const Duration(seconds: 1));
    } else {
      _poll?.cancel();
      _poll = null;
    }
  }

  void dispose() {
    _closed = true;
    _stopFollowing();
    _poll?.cancel();
    query.dispose();
  }

  Future<void> _busy(
    Signal<Set<String>> set,
    String id,
    Future<Object?> Function() action,
  ) async {
    set.value = {...set.value, id};
    await action();
    if (_closed) return;
    set.value = {...set.value}..remove(id);
    query.refetch();
  }

  @override
  void install(AcceleratorPack pack) => unawaited(_install(pack));

  Future<void> _install(AcceleratorPack pack) async {
    if (pack.terms != null && !await _acceptTerms(pack)) return;
    await _busy(
      busyPacks,
      pack.id,
      () => getIt<ToastService>().attempt(
        () => getIt<GraphqlService>().run(
          GInstallAcceleratorPackReq((b) => b.vars.id = pack.id),
        ),
      ),
    );
  }

  @override
  void cancel(AcceleratorPack pack) => unawaited(
    _busy(
      busyPacks,
      pack.id,
      () => getIt<ToastService>().attempt(
        () => getIt<GraphqlService>().run(
          GCancelAcceleratorPackInstallReq((b) => b.vars.id = pack.id),
        ),
      ),
    ),
  );

  @override
  void remove(AcceleratorPack pack) => unawaited(_remove(pack));

  Future<void> _remove(AcceleratorPack pack) async {
    final confirmed = await confirmAction(
      title: 'Remove ${pack.name}?',
      message: 'Nothing runs on it from now on. Its library stays in memory until the server restarts.',
      confirmLabel: 'Remove',
      danger: true,
    );
    if (!confirmed || _closed) return;
    await _busy(
      busyPacks,
      pack.id,
      () => getIt<ToastService>().attempt(
        () => getIt<GraphqlService>().run(
          GRemoveAcceleratorPackReq((b) => b.vars.id = pack.id),
        ),
        success: '${pack.name} removed',
      ),
    );
  }

  @override
  void setDevice(InferenceWorkload workload, GInferenceDevice? device) =>
      unawaited(
        _busy(
          savingWorkloads,
          workload.id,
          () => getIt<ToastService>().attempt(
            () => getIt<GraphqlService>().run(
              GSetInferenceDeviceReq(
                (b) => b.vars
                  ..workload = workload.id
                  ..device = device,
              ),
            ),
            success: 'Saved; models load there on their next run',
          ),
        ),
      );
}

/// Asks before downloading a pack whose terms are more than an open license.
Future<bool> _acceptTerms(AcceleratorPack pack) async {
  final accepted = await getIt<NavService>().openSheet<bool>(
    (context) => AdminSheet(
      title: 'Install ${pack.name}?',
      footer: [
        NfButton(
          label: 'Cancel',
          style: NfButtonStyle.ghost,
          onPressed: () => Navigator.of(context).pop(false),
        ),
        NfButton(
          label: 'Install',
          style: NfButtonStyle.primary,
          onPressed: () => Navigator.of(context).pop(true),
        ),
      ],
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Downloads ${pack.name} (${size(pack.downloadBytes)}) from PyPI. It’s licensed under ${pack.license}:',
            style: NfType.bodyMuted,
          ),
          const SizedBox(height: 8),
          SelectableText(pack.terms!, style: NfType.mono),
        ],
      ),
    ),
  );
  return accepted ?? false;
}

/// The section's three blocks, drawn from one answer of `inference`.
class AccelerationView extends SignalWidget {
  const AccelerationView({
    super.key,
    required this.info,
    required this.actions,
  });

  final InferenceInfo info;
  final AccelerationActions actions;

  @override
  Widget build(BuildContext context) => AdminStack(
    children: [
      if (info.runtimeError case final error?)
        Notice('ONNX Runtime couldn’t load: $error', warn: true),
      _hardwarePanel(),
      _packsPanel(),
      _workloadsPanel(),
    ],
  );

  Widget _hardwarePanel() {
    final hardware = info.hardware.toList();
    return AccountPanel(
      icon: PhosphorIconsRegular.graphicsCard,
      title: 'Hardware',
      detail: 'The GPUs and NPUs in this server, and what can drive them.',
      child: hardware.isEmpty
          ? Text(
              'No GPU or NPU found; models run on the CPU.',
              style: NfType.small,
            )
          : _rows([
              for (final device in hardware)
                _hardwareRow(
                  device,
                  several:
                      hardware.where((d) => d.kind == device.kind).length > 1,
                ),
            ]),
    );
  }

  Widget _hardwareRow(InferenceHardware device, {required bool several}) {
    final total = device.memoryTotal;
    final free = device.memoryFree;
    final pack = _packFor(device);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 4,
      children: [
        Row(
          children: [
            Expanded(child: Text(device.label, style: nfText(14, weight: 600))),
            const SizedBox(width: 8),
            NfChip(device.kind.name, look: NfChipLook.outline),
          ],
        ),
        if (several && device.location != null)
          Text(device.location!, style: NfType.mono.copyWith(fontSize: 11.5)),
        if (total != null)
          Text(
            free == null
                ? '${_gigabytes(total)} of memory'
                : '${_gigabytes(free)} free of ${_gigabytes(total)}',
            style: NfType.caption,
          ),
        const SizedBox(height: 2),
        if (device.backends.isEmpty)
          Text(
            pack == null
                ? 'Nothing can drive it yet.'
                : 'Nothing can drive it yet. Install ${pack.name} below.',
            style: nfText(13, color: NfColors.warning),
          )
        else
          Wrap(
            spacing: 5,
            runSpacing: 5,
            children: [
              for (final backend in device.backends)
                NfChip(backend, look: NfChipLook.outline),
            ],
          ),
      ],
    );
  }

  /// The recommended pack for [device]'s vendor and kind, if there is one.
  AcceleratorPack? _packFor(InferenceHardware device) {
    for (final pack in info.packs) {
      if (pack.recommended &&
          pack.kinds.contains(device.kind) &&
          pack.vendors.any(
            (vendor) => vendor.toLowerCase() == device.vendor.toLowerCase(),
          )) {
        return pack;
      }
    }
    return null;
  }

  Widget _packsPanel() => AccountPanel(
    icon: PhosphorIconsRegular.package,
    title: 'Accelerator packs',
    detail: 'Vendor providers for ONNX Runtime. Each drives a family of GPUs or NPUs.',
    child: AdminStack(
      children: [
        if (!info.packsDownloadable)
          Text(
            'Packs can’t be downloaded on this server: it has no data directory.',
            style: NfType.caption,
          ),
        if (info.packs.isEmpty)
          Text('No packs for this platform.', style: NfType.small)
        else
          _rows([
            for (final pack in info.packs)
              AcceleratorPackTile(pack: pack, info: info, actions: actions),
          ]),
      ],
    ),
  );

  Widget _workloadsPanel() => AccountPanel(
    icon: PhosphorIconsRegular.cpu,
    title: 'Where models run',
    detail: 'Each kind of model runs on its own choice of device.',
    child: info.workloads.isEmpty
        ? Text('No models run on this server.', style: NfType.small)
        : _rows([
            for (final workload in info.workloads)
              InferenceWorkloadTile(workload: workload, actions: actions),
          ]),
  );

  /// Rows split by hairlines.
  Widget _rows(List<Widget> rows) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      for (final (index, row) in rows.indexed) ...[
        if (index > 0)
          const Padding(
            padding: EdgeInsets.symmetric(vertical: 14),
            child: Divider(height: 1, color: NfColors.line),
          ),
        row,
      ],
    ],
  );
}

/// One accelerator pack: what it drives, where it stands, and installing or
/// removing it.
class AcceleratorPackTile extends SignalWidget {
  const AcceleratorPackTile({
    super.key,
    required this.pack,
    required this.info,
    required this.actions,
  });

  final AcceleratorPack pack;
  final InferenceInfo info;
  final AccelerationActions actions;

  @override
  Widget build(BuildContext context) {
    final busy = actions.busyPacks.value.contains(pack.id);
    final state = pack.state;
    final installable =
        info.packsDownloadable &&
        (state == GAcceleratorState.NOT_INSTALLED ||
            state == GAcceleratorState.FAILED);
    final origin = switch (pack.source) {
      GAcceleratorSource.BUNDLED => 'Built in',
      GAcceleratorSource.SYSTEM => 'Provided by the system',
      _ => '${size(pack.downloadBytes)} download',
    };
    final status = _status();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 8,
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 2,
                children: [
                  Text(pack.name, style: nfText(14, weight: 600)),
                  Text(pack.summary, style: NfType.small),
                ],
              ),
            ),
            if (status != null) ...[const SizedBox(width: 8), status],
          ],
        ),
        Wrap(
          spacing: 5,
          runSpacing: 5,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (pack.recommended)
              const NfChip(
                'Recommended for your hardware',
                tone: ChipTone.progress,
              ),
            for (final vendor in pack.vendors)
              NfChip(vendor, look: NfChipLook.outline),
            Padding(
              padding: const EdgeInsets.only(left: 3),
              child: Text('$origin · ${pack.license}', style: NfType.caption),
            ),
          ],
        ),
        if (state == GAcceleratorState.DOWNLOADING) _progress(),
        if (state == GAcceleratorState.LOAD_FAILED)
          Notice(
            'Couldn’t load: ${pack.error ?? 'no reason given'}',
            warn: true,
          ),
        if (state == GAcceleratorState.FAILED)
          Notice(pack.error ?? 'The download failed.'),
        if (installable ||
            pack.removable ||
            state == GAcceleratorState.DOWNLOADING)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              if (installable)
                NfButton(
                  label: state == GAcceleratorState.FAILED
                      ? 'Retry'
                      : 'Install',
                  style: NfButtonStyle.primary,
                  size: NfButtonSize.small,
                  busy: busy,
                  onPressed: busy ? null : () => actions.install(pack),
                ),
              if (state == GAcceleratorState.DOWNLOADING)
                NfButton(
                  label: 'Cancel',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  onPressed: busy ? null : () => actions.cancel(pack),
                ),
              if (pack.removable && !_packMoving(pack))
                NfButton(
                  label: 'Remove',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  busy: busy,
                  onPressed: busy ? null : () => actions.remove(pack),
                ),
            ],
          ),
      ],
    );
  }

  Widget? _status() => switch (pack.state) {
    GAcceleratorState.LOADED => NfChip(
      'Loaded · ${plural(pack.devices ?? 0, 'device')}',
      tone: ChipTone.success,
    ),
    GAcceleratorState.INSTALLED => const NfChip('Installed'),
    GAcceleratorState.LOAD_FAILED => const NfChip(
      'Couldn’t load',
      tone: ChipTone.warning,
    ),
    GAcceleratorState.DOWNLOADING => const NfChip(
      'Downloading',
      tone: ChipTone.progress,
    ),
    GAcceleratorState.UNPACKING => const NfChip(
      'Unpacking…',
      tone: ChipTone.progress,
      leading: ChipSpinner(),
    ),
    GAcceleratorState.FAILED => const NfChip('Failed', tone: ChipTone.danger),
    _ => null,
  };

  Widget _progress() {
    final done = pack.bytesDone ?? 0;
    final total = pack.bytesTotal;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 6,
      children: [
        if (total != null && total > 0)
          Meter(pct: ratio(done, total), warn: 101, bad: 101, thin: true)
        else
          const NfProgressBar(value: null),
        Text(
          total != null && total > 0
              ? '${size(done)} of ${size(total)}'
              : size(done),
          style: NfType.caption,
        ),
      ],
    );
  }
}

/// One kind of model and the device it runs on.
class InferenceWorkloadTile extends SignalWidget {
  const InferenceWorkloadTile({
    super.key,
    required this.workload,
    required this.actions,
    this.compact = false,
  });

  final InferenceWorkload workload;
  final AccelerationActions actions;

  /// Just what it is and where it runs, for a list of them in the setup guide.
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final saving = actions.savingWorkloads.value.contains(workload.id);
    final inUse = workload.inUse;
    final minMemory = workload.minMemoryBytes;
    final segments = AdminSegments<GInferenceDevice>(
      items: [
        for (final device in const [
          GInferenceDevice.CPU,
          GInferenceDevice.GPU,
          GInferenceDevice.NPU,
          GInferenceDevice.AUTO,
        ])
          (device, deviceLabel(device)),
      ],
      value: workload.device,
      disabled: workload.gpuOnly
          ? const {GInferenceDevice.CPU, GInferenceDevice.NPU}
          : const {},
      onChanged: (device) {
        if (saving || device == workload.device) return;
        actions.setDevice(workload, device);
      },
    );
    if (compact) return _compact(segments);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 4,
      children: [
        Row(
          children: [
            Expanded(
              child: Text(workload.label, style: nfText(14, weight: 600)),
            ),
            if (workload.gpuOnly) ...[
              const SizedBox(width: 8),
              const NfChip('GPU only', look: NfChipLook.outline),
            ],
          ],
        ),
        Text(workload.description, style: NfType.small),
        const SizedBox(height: 6),
        segments,
        Wrap(
          spacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              'Default: ${deviceLabel(workload.defaultDevice)}',
              style: NfType.caption,
            ),
            if (workload.overridden)
              NfButton(
                label: 'Use default',
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                onPressed: saving
                    ? null
                    : () => actions.setDevice(workload, null),
              ),
          ],
        ),
        Text(
          inUse == null ? 'Not loaded yet' : 'Running on $inUse',
          style: nfText(13.5, color: NfColors.text2),
        ),
        if (minMemory != null)
          Text('Needs ${_gigabytes(minMemory)} free', style: NfType.caption),
        if (workload.fellBack)
          const Notice(
            'It asked for an accelerator but runs on the CPU. Install a pack above that drives this hardware.',
            warn: true,
          ),
        if (workload.error case final error?) Notice(error, warn: true),
      ],
    );
  }

  /// What it is on the left and where it runs on the right, stacked when
  /// there's no room for both.
  Widget _compact(Widget segments) => LayoutBuilder(
    builder: (context, constraints) {
      final about = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 2,
        children: [
          Text(workload.label, style: nfText(14, weight: 600)),
          Text(workload.description, style: NfType.caption),
        ],
      );
      final narrow = constraints.maxWidth < 560;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 8,
        children: [
          if (narrow) ...[
            about,
            segments,
          ] else
            Row(
              children: [
                Expanded(child: about),
                const SizedBox(width: 16),
                segments,
              ],
            ),
          if (workload.fellBack)
            const Notice(
              'It asked for an accelerator but runs on the CPU. Install an accelerator pack on This server.',
              warn: true,
            ),
          if (workload.error case final error?) Notice(error, warn: true),
        ],
      );
    },
  );
}
