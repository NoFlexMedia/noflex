// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../admin/admin_photos.dart';
import '../../admin/database_encryption.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// What's encrypted on this server, what opens it, and keeping a copy of that
/// elsewhere.
class KeysStep extends StatelessWidget {
  const KeysStep(this.guide, {super.key});
  final StepContext guide;

  @override
  Widget build(BuildContext context) => const StepPage(
    eyebrow: 'Keeping it safe',
    title: 'Encryption keys',
    lead:
        'Some of what this server stores is encrypted on its disk, so a '
        'stolen disk or a careless backup gives nothing away. Encryption is '
        'only as good as its key, though: lose the key and what it locks is '
        'gone for good.',
    wide: true,
    children: [
      SGrid(
        stagger: true,
        children: [
          _What(
            icon: PhosphorIconsRegular.database,
            tone: SIconTone.on,
            title: 'The database',
            subtitle: 'Your choice, below',
            body:
                'Accounts, watch history, settings and what plugins store, '
                'under database.key.',
          ),
          _What(
            icon: PhosphorIconsRegular.lockSimple,
            tone: SIconTone.on,
            title: 'Encrypted photos',
            subtitle: 'Where their owner chose it',
            body:
                'Encrypted Photos libraries and every Locked Folder, under '
                'photos.key.',
          ),
          _What(
            icon: PhosphorIconsRegular.hardDrives,
            title: 'Your media',
            subtitle: 'Never touched',
            body:
                'Films, shows, music and books stay as they are in your '
                'folders, readable by anything.',
          ),
        ],
      ),
      SSection(
        title: 'Encrypt the database?',
        body:
            'Most servers should. Leave it off if you’d rather read the '
            'database with other tools, or can’t keep a key safe somewhere '
            'other than the server. You can change this later in '
            'Administration → General.',
        child: DatabaseEncryption(),
      ),
      PhotoKeyBackup(),
      Learn(
        title: 'Where to keep the copy',
        figure: FlowDiagram(
          nodes: [
            FlowNode(
              icon: PhosphorIconsRegular.hardDrives,
              title: 'Server',
              detail: 'its disks and backups',
            ),
            FlowNode(
              icon: PhosphorIconsRegular.key,
              title: 'The keys',
              lit: true,
            ),
            FlowNode(
              icon: PhosphorIconsRegular.vault,
              title: 'Somewhere else',
              detail: 'a password manager',
            ),
          ],
        ),
        children: [
          LearnText(
            '**Not beside the server’s backups.** A backup with its key next '
            'to it is a backup anyone can read. A password manager, an '
            'encrypted USB stick in a drawer, or a printed copy all work.',
          ),
          LearnText(
            '**If the server’s disk dies**, restore its data folder from '
            'backup and put the key files back into it under the same names. '
            'Everything opens again.',
          ),
          LearnText(
            'A key is made when something first needs it. If you start an '
            'encrypted Photos library or a Locked Folder later, back up again '
            'then; Administration → Photos keeps this button.',
          ),
        ],
      ),
    ],
  );
}

class _What extends StatelessWidget {
  const _What({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.body,
    this.tone = SIconTone.plain,
  });

  final IconData icon;
  final SIconTone tone;
  final String title;
  final String subtitle;
  final String body;

  @override
  Widget build(BuildContext context) => SCard(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 10,
      children: [
        SCardHead(icon: icon, tone: tone, title: title, subtitle: subtitle),
        SText(body),
      ],
    ),
  );
}
