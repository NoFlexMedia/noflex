// SPDX-License-Identifier: AGPL-3.0-only
//
// Picking some of the viewer's own people and pets by face, as the web's
// `PeoplePicker.svelte`, for sharing only the photos they're in.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_state.dart';
import 'people_page.dart';

class PeoplePicker extends StatefulWidget {
  const PeoplePicker({super.key, required this.selected});

  /// The picked people's ids.
  final Signal<Set<String>> selected;

  @override
  State<PeoplePicker> createState() => _PeoplePickerState();
}

class _PeoplePickerState extends State<PeoplePicker> {
  final _people = signal<List<Cluster>?>(null);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final found = await loadPeople(policy: FetchPolicy.CacheAndNetwork);
      _people.value = [
        for (final cluster in [...found.people, ...found.pets])
          if (!cluster.hidden) cluster,
      ];
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  void _toggle(String id) {
    final next = {...widget.selected.value};
    if (!next.remove(id)) next.add(id);
    widget.selected.value = next;
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final people = _people.value;
      if (people == null) {
        if (_error.value case final error?) {
          return Text(error, style: NfType.caption);
        }
        return const NfSkeleton(height: 84);
      }
      if (people.isEmpty) {
        return Text(
          'Nobody’s been recognized in your photos yet. Faces and pets show '
          'up here once the server has read them.',
          style: NfType.caption,
        );
      }
      final selected = widget.selected.value;
      return Wrap(
        spacing: 6,
        runSpacing: 6,
        children: [
          for (final person in people)
            _Person(
              person: person,
              on: selected.contains(person.id),
              onTap: () => _toggle(person.id),
            ),
        ],
      );
    },
  );
}

class _Person extends StatelessWidget {
  const _Person({required this.person, required this.on, required this.onTap});
  final Cluster person;
  final bool on;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final name =
        person.name ?? (person.kind == GDetectionKind.PET ? 'Pet' : 'Unnamed');
    return Semantics(
      button: true,
      toggled: on,
      label: name,
      excludeSemantics: true,
      child: InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(NfRadii.m),
        child: SizedBox(
          width: 76,
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 2),
            child: Column(
              children: [
                Stack(
                  clipBehavior: Clip.none,
                  children: [
                    AnimatedContainer(
                      duration: NfMotion.fast,
                      padding: const EdgeInsets.all(2),
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        border: Border.all(
                          color: on ? NfColors.accent : Colors.transparent,
                          width: 3,
                        ),
                      ),
                      child: clusterFace(person, size: 52),
                    ),
                    if (on)
                      Positioned(
                        right: -2,
                        bottom: -2,
                        child: Container(
                          width: 20,
                          height: 20,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: NfColors.accent,
                            border: Border.all(color: NfColors.bg, width: 2),
                          ),
                          child: const Icon(
                            PhosphorIconsBold.check,
                            size: 11,
                            color: NfColors.accentInk,
                          ),
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: 4),
                Text(
                  name,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(
                    12,
                    color: on
                        ? NfColors.text
                        : person.name == null
                        ? NfColors.text3
                        : NfColors.text2,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
