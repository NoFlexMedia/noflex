// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/library_works.req.gql.dart';
import '../../graphql/queries/__generated__/work_sections.data.gql.dart';
import '../../graphql/queries/__generated__/work_sections.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../books/book_shelf.dart';
import 'work_browser.dart';

/// Every top-level work in one library, for those who browse by folder.
class LibraryScreen extends StatelessWidget {
  const LibraryScreen({
    super.key,
    required this.libraryId,
    required this.title,
    this.server,
  });

  final String libraryId;
  final String title;

  /// A linked server's library, when it's not the home server's.
  final ServerRef? server;

  Future<(List<WorkSummary>, String?)> _page(
    String? after,
    GWorkFilterInput? filter,
    GSortOrder sort,
  ) async {
    final data = await getIt<GraphqlService>().run(
      GLibraryWorksReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.library = libraryId
          ..vars.sort = sort
          ..vars.after = after
          ..vars.filter = (filter ?? GWorkFilterInput())
              .rebuild((f) => f.recursive = false)
              .toBuilder(),
      ),
      server: server,
    );
    final info = data.works.pageInfo;
    return (
      [
        for (final work in data.works.nodes)
          WorkSummary.fromCard(work, server: server),
      ],
      info.hasNextPage ? info.endCursor : null,
    );
  }

  Future<Iterable<GWorkSectionsData_workSections>> _sections(
    GWorkFilterInput? filter,
    GSortOrder sort,
  ) async {
    final data = await getIt<GraphqlService>().run(
      GWorkSectionsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.library = libraryId
          ..vars.sort = sort
          ..vars.filter = (filter ?? GWorkFilterInput())
              .rebuild((f) => f.recursive = false)
              .toBuilder(),
      ),
      server: server,
    );
    return data.workSections;
  }

  @override
  Widget build(BuildContext context) {
    // A Books or Audiobooks library opens on the book shelf.
    final kind = server != null
        ? null
        : getIt<SessionService>().libraries
              .peek()
              .where((library) => library.id == libraryId)
              .firstOrNull
              ?.kind;
    if (kind == GLibraryKind.BOOKS || kind == GLibraryKind.AUDIOBOOKS) {
      return BookShelfScreen(title: title, libraryId: libraryId);
    }
    return Scaffold(
      appBar: NfPageBar(title: title),
      body: WorkBrowser(
        page: _page,
        sections: _sections,
        sortKey: librarySortKey(libraryId),
      ),
    );
  }
}
