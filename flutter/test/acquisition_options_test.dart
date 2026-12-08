// SPDX-License-Identifier: AGPL-3.0-only
//
// A connection's options as its plugin describes them: which fields and
// choices show for a route or request, how a dependent option follows the one
// it depends on, and what a change clears.

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/acquisition_options.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/acquisition_option_field_fields.data.gql.dart';

Map<String, Object?> choice(
  String value, {
  List<String> kinds = const [],
  bool? uhd,
  String? parent,
  bool isDefault = false,
}) => {
  '__typename': 'AcquisitionOptionChoice',
  'value': value,
  'label': 'Label $value',
  'detail': null,
  'kinds': kinds,
  'quality4K': uhd,
  'parent': parent,
  'isDefault': isDefault,
};

OptionField field(
  String key, {
  String kind = 'CHOICE',
  List<String> kinds = const [],
  String? dependsOn,
  List<Map<String, Object?>> choices = const [],
}) => GAcquisitionOptionFieldFieldsData.fromJson({
  '__typename': 'AcquisitionOptionField',
  'key': key,
  'label': 'Field $key',
  'description': null,
  'kind': kind,
  'kinds': kinds,
  'dependsOn': dependsOn,
  'choices': choices,
})!;

const OptionScope anyRoute = (kinds: [], uhd: null);
const OptionScope film = (kinds: [GWorkKind.MOVIE], uhd: false);
const OptionScope film4K = (kinds: [GWorkKind.MOVIE], uhd: true);

void main() {
  // A service fronting several servers: the server picks which profiles and
  // folders there are.
  final server = field(
    'server',
    choices: [
      choice('films', kinds: ['MOVIE'], uhd: false, isDefault: true),
      choice('films4k', kinds: ['MOVIE'], uhd: true),
      choice('shows', kinds: ['SERIES']),
    ],
  );
  final profile = field(
    'profile',
    dependsOn: 'server',
    choices: [
      choice('hd', parent: 'films', isDefault: true),
      choice('uhd', parent: 'films4k', isDefault: true),
      choice('tv', parent: 'shows'),
    ],
  );
  final folder = field(
    'folder',
    dependsOn: 'profile',
    choices: [
      choice('/films', parent: 'hd'),
      choice('/films4k', parent: 'uhd'),
    ],
  );
  final fields = [server, profile, folder];

  List<String> shown(OptionField f, OptionValues values, OptionScope scope) => [
    for (final c in visibleChoices(f, fields, values, scope)) c.value,
  ];

  group('choices', () {
    test('only those for the kind and quality show', () {
      expect(shown(server, const {}, film), ['films']);
      expect(shown(server, const {}, film4K), ['films4k']);
      expect(shown(server, const {}, anyRoute), ['films', 'films4k', 'shows']);
    });

    test('an unset parent narrows by its default', () {
      expect(shown(profile, const {}, film), ['hd']);
    });

    test('a set parent narrows by its value', () {
      expect(
        shown(profile, const {
          'server': ['shows'],
        }, anyRoute),
        ['tv'],
      );
    });

    test('a parent with no default among what fits narrows nothing', () {
      expect(shown(profile, const {}, film4K), ['hd', 'uhd', 'tv']);
    });

    test('a parent narrows its children in turn', () {
      expect(shown(folder, const {}, film), ['/films']);
    });

    test('a field asked only of other kinds is not asked', () {
      final seriesOnly = field('type', kinds: ['SERIES']);
      expect(optionApplies(seriesOnly, film), isFalse);
      expect(optionApplies(seriesOnly, anyRoute), isTrue);
      expect(
        optionApplies(seriesOnly, (kinds: [GWorkKind.SERIES], uhd: null)),
        isTrue,
      );
    });
  });

  group('settling', () {
    test('a new parent clears children it no longer offers', () {
      final settled = settleOptions(fields, const {
        'server': ['films4k'],
        'profile': ['hd'],
        'folder': ['/films'],
      }, anyRoute);
      expect(settled, {
        'server': ['films4k'],
      });
    });

    test('children that still fit stay', () {
      final values = {
        'server': ['films'],
        'profile': ['hd'],
        'folder': ['/films'],
      };
      expect(settleOptions(fields, values, film), values);
    });

    test('a new quality clears a choice offered only for the other', () {
      expect(
        settleOptions(fields, const {
          'server': ['films4k'],
        }, film),
        isEmpty,
      );
    });

    test('keys the connection does not describe are kept', () {
      expect(
        settleOptions(const [], const {
          'profile': ['7'],
        }, film),
        {
          'profile': ['7'],
        },
      );
    });

    test('a cycle in what a plugin describes settles', () {
      final a = field(
        'a',
        dependsOn: 'b',
        choices: [choice('1', parent: '2')],
      );
      final b = field(
        'b',
        dependsOn: 'a',
        choices: [choice('2', parent: '1')],
      );
      expect(
        settleOptions(
          [a, b],
          const {
            'a': ['1'],
            'b': ['2'],
          },
          anyRoute,
        ),
        {
          'a': ['1'],
          'b': ['2'],
        },
      );
    });
  });

  test('values go as the API takes them, empty ones left out', () {
    final inputs = optionInputs(const {
      'tags': ['2', '1'],
      'profile': ['4'],
      'folder': [],
    }).build();
    expect(
      [for (final input in inputs) '${input.key}=${input.Gvalues.join(',')}'],
      ['profile=4', 'tags=2,1'],
    );
  });

  testWidgets('a form shows what applies, each starting at its default', (
    tester,
  ) async {
    OptionValues? changed;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: AcquisitionOptionsForm(
              fields: [
                server,
                field('type', kinds: ['SERIES'], choices: [choice('anime')]),
                field('monitor', kind: 'SWITCH'),
                field(
                  'tags',
                  kind: 'MULTI_CHOICE',
                  choices: [
                    choice('a'),
                    choice('b', kinds: ['SERIES']),
                  ],
                ),
              ],
              values: const {},
              scope: film,
              onChanged: (values) => changed = values,
            ),
          ),
        ),
      ),
    );
    expect(find.text('Field server'), findsOneWidget);
    expect(find.text('Field type'), findsNothing);
    expect(find.text('Field monitor'), findsOneWidget);
    expect(find.text('Its default'), findsNWidgets(2));
    expect(find.text('Label a'), findsOneWidget);
    expect(find.text('Label b'), findsNothing);

    await tester.tap(find.text('Label a'));
    expect(changed, {
      'tags': ['a'],
    });
  });
}
