// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/admin_acceleration.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/admin_inference.data.gql.dart';
import 'package:noflex/widgets/nf_chip.dart';
import 'package:signals_flutter/signals_flutter.dart';

const _mb = 1024 * 1024;
const _gb = 1024 * _mb;

Map<String, dynamic> _pack(
  String id,
  String name, {
  String state = 'NOT_INSTALLED',
  String? source,
  bool recommended = false,
  bool removable = false,
  int? devices,
  String? terms,
  List<String> vendors = const ['NVIDIA'],
}) => {
  'id': id,
  'name': name,
  'summary': '$name for ONNX Runtime.',
  'vendors': vendors,
  'kinds': ['GPU'],
  'license': 'MIT',
  'terms': terms,
  'downloadBytes': 145 * _mb,
  'diskBytes': 400 * _mb,
  'bundled': source == 'BUNDLED',
  'source': source,
  'state': state,
  'bytesDone': null,
  'bytesTotal': null,
  'error': null,
  'devices': devices,
  'recommended': recommended,
  'removable': removable,
};

Map<String, dynamic> _workload(
  String id,
  String label, {
  bool gpuOnly = false,
  String device = 'CPU',
  String? inUse,
  int? minMemoryBytes,
}) => {
  'id': id,
  'label': label,
  'description': 'What $label does.',
  'gpuOnly': gpuOnly,
  'minMemoryBytes': minMemoryBytes,
  'device': device,
  'defaultDevice': device,
  'overridden': false,
  'inUse': inUse,
  'fellBack': false,
  'error': null,
};

final _info = GAdminInferenceData.fromJson({
  'inference': {
    'runtimeLibrary': '/usr/lib/libonnxruntime.so',
    'runtimeError': null,
    'packsDownloadable': true,
    'hardware': [
      {
        'kind': 'GPU',
        'vendor': 'NVIDIA',
        'label': 'NVIDIA GeForce RTX 4090',
        'discrete': true,
        'location': '0000:01:00.0',
        'memoryTotal': 24 * _gb,
        'memoryFree': (21.2 * _gb).round(),
        'backends': <String>[],
      },
    ],
    'packs': [
      _pack('tensorrt-rtx', 'TensorRT for RTX', recommended: true),
      _pack(
        'openvino',
        'OpenVINO',
        state: 'LOADED',
        source: 'BUNDLED',
        devices: 1,
        vendors: ['Intel'],
      ),
    ],
    'workloads': [
      _workload('search', 'Search', inUse: 'CPU'),
      _workload(
        'photos.faces',
        'Faces',
        gpuOnly: true,
        device: 'GPU',
        minMemoryBytes: 4 * _gb,
      ),
    ],
  },
})!.inference;

class _Actions implements AccelerationActions {
  @override
  final busyPacks = signal<Set<String>>(const {});
  @override
  final savingWorkloads = signal<Set<String>>(const {});

  final installed = <String>[];
  final devices = <(String, GInferenceDevice?)>[];

  @override
  void install(AcceleratorPack pack) => installed.add(pack.id);
  @override
  void cancel(AcceleratorPack pack) {}
  @override
  void remove(AcceleratorPack pack) {}
  @override
  void setDevice(InferenceWorkload workload, GInferenceDevice? device) =>
      devices.add((workload.id, device));
}

void main() {
  // A phone's pane: a layout that doesn't fit fails the pump.
  testWidgets('draws hardware, packs and workloads, and keeps a GPU-only '
      'workload off the CPU', (tester) async {
    final actions = _Actions();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: SizedBox(
              width: 340,
              child: AccelerationView(info: _info, actions: actions),
            ),
          ),
        ),
      ),
    );
    expect(tester.takeException(), isNull);

    expect(find.text('NVIDIA GeForce RTX 4090'), findsOneWidget);
    expect(find.text('21.2 GB free of 24 GB'), findsOneWidget);
    // One GPU: its address says nothing.
    expect(find.text('0000:01:00.0'), findsNothing);
    expect(
      find.text('Nothing can drive it yet. Install TensorRT for RTX below.'),
      findsOneWidget,
    );

    expect(find.text('Recommended for your hardware'), findsOneWidget);
    expect(find.text('145 MB download · MIT'), findsOneWidget);
    expect(find.text('Loaded · 1 device'), findsOneWidget);
    expect(find.text('Built in · MIT'), findsOneWidget);
    expect(find.text('Install'), findsOneWidget);

    expect(find.text('Running on CPU'), findsOneWidget);
    expect(find.text('Not loaded yet'), findsOneWidget);
    expect(find.text('GPU only'), findsOneWidget);
    expect(find.text('Needs 4 GB free'), findsOneWidget);

    // A workload's device choices, not the hardware's tags.
    Finder choice(String label) => find.byWidgetPredicate(
      (widget) =>
          widget is NfChip && widget.label == label && widget.selected != null,
    );
    NfChip chip(String label, int workload) =>
        tester.widget(choice(label).at(workload));
    expect(chip('CPU', 0).onTap, isNotNull);
    expect(chip('CPU', 1).onTap, isNull);
    expect(chip('NPU', 1).onTap, isNull);
    expect(chip('Auto', 1).onTap, isNotNull);

    await tester.ensureVisible(choice('CPU').at(1));
    await tester.tap(choice('CPU').at(1), warnIfMissed: false);
    await tester.ensureVisible(choice('GPU').at(0));
    await tester.tap(choice('GPU').at(0));
    expect(actions.devices, [('search', GInferenceDevice.GPU)]);

    await tester.ensureVisible(find.text('Install'));
    await tester.tap(find.text('Install'));
    expect(actions.installed, ['tensorrt-rtx']);
  });
}
