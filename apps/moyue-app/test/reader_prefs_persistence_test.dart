import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

class _PrefsSdk extends MemorySdk {
  final openedStyles = <Json>[];

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    if (method == 'reader_list_fonts') {
      return ['Noto Serif SC', 'Source Han Serif', 'Custom Face'];
    }
    if (method == 'reader_open') {
      openedStyles.add(Map<String, dynamic>.from(request['style'] as Json));
    }
    return super.call(method, request);
  }
}

Future<Directory> _tempDirectory() async {
  final directory = await Directory.systemTemp.createTemp(
    'moyue-reader-prefs-',
  );
  addTearDown(() => directory.delete(recursive: true));
  return directory;
}

void main() {
  test(
    'per-book typography survives disposing and rebuilding AppState',
    () async {
      final directory = await _tempDirectory();
      final first = AppState(_PrefsSdk(), dataDirectory: directory);
      await first.initialize();
      final book = first.books.first;
      await first.openBook(book);

      first.setFontSize(31);
      first.setLineHeight(2.1);
      first.setMargin(72);
      await first.setFontFace('Source Han Serif');
      first.setVertical(true);
      first.setFineTypesetting(true);
      first.setForceBwText(true);
      first.setTwoPage(true);
      first.setPaper(ReaderPaper.beige);
      first.setThemeStyle(MoyueThemeStyle.editorial);
      await first.closeBook();
      first.dispose();

      final prefsFile = File('${directory.path}/reader_prefs.json');
      expect(prefsFile.existsSync(), isTrue);
      final document =
          jsonDecode(await prefsFile.readAsString()) as Map<String, dynamic>;
      expect(document['version'], 1);
      expect(document['global'], isA<Map<String, dynamic>>());
      final savedBooks = document['books'] as Map<String, dynamic>;
      expect(savedBooks, contains(book.hash));
      expect(
        (savedBooks[book.hash] as Map<String, dynamic>)['font_size'],
        31.0,
      );

      final sdk = _PrefsSdk();
      final restarted = AppState(sdk, dataDirectory: directory);
      addTearDown(restarted.dispose);
      await restarted.initialize();

      // The global default is restored before any book is opened.
      expect(restarted.fontSize, 31);
      expect(restarted.lineHeight, 2.1);
      expect(restarted.margin, 72);
      expect(restarted.fontFace, 'Source Han Serif');
      expect(restarted.vertical, isTrue);
      expect(restarted.fineTypesetting, isTrue);
      expect(restarted.forceBwText, isTrue);
      expect(restarted.twoPage, isTrue);
      expect(restarted.paper, ReaderPaper.beige);
      expect(restarted.themeStyle, MoyueThemeStyle.editorial);

      final reopened = restarted.books.firstWhere(
        (item) => item.hash == book.hash,
      );
      await restarted.openBook(reopened);
      await restarted.closeBook();

      expect(restarted.fontSize, 31);
      expect(restarted.lineHeight, 2.1);
      expect(restarted.margin, 72);
      expect(restarted.fontFace, 'Source Han Serif');
      expect(restarted.vertical, isTrue);
      expect(restarted.fineTypesetting, isTrue);
      expect(restarted.forceBwText, isTrue);
      expect(restarted.twoPage, isTrue);
      expect(restarted.paper, ReaderPaper.beige);
      expect(restarted.themeStyle, MoyueThemeStyle.editorial);

      final style = sdk.openedStyles.single;
      expect(style['font_size_px'], 31);
      expect(style['line_spacing_percent'], 210);
      expect(style['margin_horizontal_px'], 72);
      expect(style['font_face'], 'Source Han Serif');
      expect(style['vertical'], isTrue);
      expect(style['fine_typesetting'], isTrue);
      expect(style['force_bw_text'], isTrue);
      expect(style['two_page'], isTrue);
    },
  );

  test('a new book inherits the most recently saved global defaults', () async {
    final directory = await _tempDirectory();
    final first = AppState(_PrefsSdk(), dataDirectory: directory);
    await first.initialize();
    first.setFontSize(29);
    first.setLineHeight(1.9);
    first.setMargin(64);
    await first.setFontFace('Source Han Serif');
    first.setVertical(true);
    first.setForceBwText(true);
    first.setPaper(ReaderPaper.bamboo);
    first.setThemeStyle(MoyueThemeStyle.editorial);
    first.dispose();

    final sdk = _PrefsSdk();
    final restarted = AppState(sdk, dataDirectory: directory);
    addTearDown(restarted.dispose);
    await restarted.initialize();
    final untouchedBook = restarted.books.last;
    await restarted.openBook(untouchedBook);

    expect(restarted.activeBook?.hash, untouchedBook.hash);
    expect(restarted.fontSize, 29);
    expect(restarted.lineHeight, 1.9);
    expect(restarted.margin, 64);
    expect(restarted.fontFace, 'Source Han Serif');
    expect(restarted.vertical, isTrue);
    expect(restarted.fineTypesetting, isTrue);
    expect(restarted.forceBwText, isTrue);
    expect(restarted.twoPage, isFalse);
    expect(restarted.paper, ReaderPaper.bamboo);
    expect(restarted.themeStyle, MoyueThemeStyle.editorial);
    expect(sdk.openedStyles.single['font_size_px'], 29);
    await restarted.closeBook();
  });

  test('two books keep independent typography snapshots', () async {
    final directory = await _tempDirectory();
    final first = AppState(_PrefsSdk(), dataDirectory: directory);
    await first.initialize();
    final bookA = first.books[0];
    final bookB = first.books[1];

    await first.openBook(bookA);
    first.setFontSize(30);
    first.setVertical(true);
    await first.closeBook();

    await first.openBook(bookB);
    first.setFontSize(24);
    first.setVertical(false);
    first.setFineTypesetting(false);
    await first.closeBook();
    first.dispose();

    final restarted = AppState(_PrefsSdk(), dataDirectory: directory);
    addTearDown(restarted.dispose);
    await restarted.initialize();

    await restarted.openBook(
      restarted.books.firstWhere((book) => book.hash == bookA.hash),
    );
    expect(restarted.fontSize, 30);
    expect(restarted.vertical, isTrue);
    expect(restarted.fineTypesetting, isTrue);
    await restarted.closeBook();

    await restarted.openBook(
      restarted.books.firstWhere((book) => book.hash == bookB.hash),
    );
    expect(restarted.fontSize, 24);
    expect(restarted.vertical, isFalse);
    expect(restarted.fineTypesetting, isFalse);
    await restarted.closeBook();
  });
}
