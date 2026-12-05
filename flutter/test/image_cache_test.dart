// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:cached_network_image/cached_network_image.dart';
import 'package:file/memory.dart';
import 'package:flutter/material.dart';
import 'package:flutter_cache_manager/flutter_cache_manager.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/utils/images.dart';

/// A cache holding one picture that never reached the disk: the file is there
/// but empty, as a crash mid-download leaves it.
class _EmptyFileCache implements BaseCacheManager {
  final removed = <String>[];
  final _files = MemoryFileSystem();

  @override
  Stream<FileResponse> getFileStream(
    String url, {
    String? key,
    Map<String, String>? headers,
    bool withProgress = false,
  }) async* {
    final file = _files.file('/cache/empty.jpg')..createSync(recursive: true);
    yield FileInfo(
      file,
      FileSource.Cache,
      DateTime.now().add(const Duration(days: 30)),
      url,
    );
  }

  @override
  Future<void> removeFile(String key) async => removed.add(key);

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  // Each test file runs alone, so the fake needn't be put back.
  testWidgets('a cached picture that fails to decode leaves the cache', (
    tester,
  ) async {
    final cache = _EmptyFileCache();
    CachedNetworkImageProvider.defaultCacheManager = cache;
    const url = 'https://media.test/image/1?w=120&token=abc';
    final key = imageCacheKey(url);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        CachedNetworkImage(
          imageUrl: url,
          cacheKey: key,
          errorListener: forgetOnError(key),
          errorWidget: (_, _, _) => const SizedBox.shrink(),
        ),
      );
      for (var i = 0; i < 20 && cache.removed.isEmpty; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
        await tester.pump();
      }
    });

    expect(cache.removed, [key]);
  });

  test('every network picture heals its cache on failure', () {
    final missing = <String>[];
    final sources = Directory('lib')
        .listSync(recursive: true)
        .whereType<File>()
        .where(
          (file) =>
              file.path.endsWith('.dart') &&
              !file.path.contains('__generated__'),
        );
    final opening = RegExp(r'CachedNetworkImage(Provider)?\(');
    for (final file in sources) {
      final text = file.readAsStringSync();
      for (final match in opening.allMatches(text)) {
        // The call's own arguments, up to its closing parenthesis.
        var depth = 0;
        var end = match.end - 1;
        for (; end < text.length; end++) {
          if (text[end] == '(') depth++;
          if (text[end] == ')' && --depth == 0) break;
        }
        if (!text.substring(match.end, end).contains('errorListener:')) {
          final line = '\n'.allMatches(text.substring(0, match.start)).length;
          missing.add('${file.path}:${line + 1}');
        }
      }
    }
    expect(
      missing,
      isEmpty,
      reason:
          'Pass errorListener: forgetOnError(cacheKey) at\n'
          '${missing.join('\n')}',
    );
  });
}
