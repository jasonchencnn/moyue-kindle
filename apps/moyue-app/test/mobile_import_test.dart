import 'dart:convert';
import 'dart:io';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/mobile/mobile_library_page.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

const _screen = Size(390, 844);
const _importKey = Key('mobile-import-book');

/// Minimal native adapter that records import paths and grows its shelf.
class _ImportSdk implements MoyueSdk {
  final List<Json> _books = <Json>[];
  final List<String> importedPaths = <String>[];
  int importCalls = 0;

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'library_list':
        return [
          for (final book in _books) {...book},
        ];
      case 'library_info':
        return {
          'managed_books_dir': '/tmp/fb02-managed-books',
          'local_count': _books.length,
          'mapped_cloud_count': 0,
        };
      case 'auth_current_session':
        return null;
      case 'storage_book_cover':
        return null;
      case 'library_import_file':
        importCalls++;
        final path = request['path'] as String;
        importedPaths.add(path);
        final name = path.split(Platform.pathSeparator).last;
        final dot = name.lastIndexOf('.');
        final book = <String, dynamic>{
          'book_hash': 'fb02-import-${_books.length}',
          'title': dot > 0 ? name.substring(0, dot) : name,
          'author': '',
          'format': dot > 0 ? name.substring(dot + 1).toUpperCase() : 'TXT',
          'local_path': path,
          'total_pages': 2,
        };
        _books.add(book);
        return {...book};
      default:
        throw const MoyueSdkException('unavailable', '此操作需要原生 SDK');
    }
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) async => const {};

  @override
  Future<void> dispose() async {}
}

Future<AppState> _pumpLibrary(
  WidgetTester tester, {
  required MoyueSdk sdk,
  MobileBookPicker? pickBook,
  Future<Directory> Function()? documentsDirectory,
}) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.android;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = _screen;
  final state = AppState(sdk);
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    debugDefaultTargetPlatformOverride = null;
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio();
  });
  await state.initialize();
  await tester.pumpWidget(
    MaterialApp(
      theme: moyueTheme(state.themeStyle),
      home: Scaffold(
        body: ListenableBuilder(
          listenable: state,
          builder: (context, child) => MobileLibraryPage(
            state: state,
            pickBook: pickBook,
            documentsDirectory: documentsDirectory,
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return state;
}

Future<void> _tapImport(WidgetTester tester, AppState state) async {
  final finder = find.byKey(_importKey);
  expect(finder, findsOneWidget);
  await tester.ensureVisible(finder);
  await tester.pumpAndSettle();
  await tester.tap(finder);
  await _settleImport(tester, state);
  await tester.pumpAndSettle();
}

/// Drives the real file I/O started by the import callback.
///
/// `testWidgets` runs inside a fake-async zone: timers and frames are virtual
/// and real `dart:io` futures only complete while [WidgetTester.runAsync] hands
/// control back to the event loop. Alternating a fake-time pump with a
/// real-async turn advances one I/O hop at a time (picker, staging, SDK import,
/// shelf reload) instead of letting `pumpAndSettle` spin on the import spinner
/// forever.
Future<void> _settleImport(WidgetTester tester, AppState state) async {
  for (var turn = 0; turn < 200; turn++) {
    await tester.pump();
    final reported =
        !state.busy &&
        find.byType(CircularProgressIndicator).evaluate().isEmpty &&
        find.byType(SnackBar).evaluate().isNotEmpty;
    if (reported) return;
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 1)),
    );
  }
  fail('导入流程未在 200 次事件循环内完成');
}

Directory _tempDir() {
  final directory = Directory.systemTemp.createTempSync('fb02-import-');
  addTearDown(() {
    if (directory.existsSync()) directory.deleteSync(recursive: true);
  });
  return directory;
}

void main() {
  testWidgets('mobile library renders the import entry at 390x844', (
    tester,
  ) async {
    final state = await _pumpLibrary(tester, sdk: MemorySdk());
    final importFinder = find.byKey(_importKey);
    expect(importFinder, findsOneWidget);
    expect(find.text('导入本地书籍'), findsOneWidget);
    expect(find.text('EPUB · TXT · PDF · MOBI · AZW3 · FB2'), findsOneWidget);
    expect(mobileBookTypeGroup.extensions, [
      'epub',
      'txt',
      'pdf',
      'mobi',
      'azw3',
      'fb2',
    ]);

    final importRect = tester.getRect(importFinder);
    final titleRect = tester.getRect(find.text('书库'));
    final searchRect = tester.getRect(
      find.byKey(const Key('mobile-library-search-toggle')),
    );
    final zlibraryRect = tester.getRect(
      find.byKey(const Key('mobile-zlibrary-open')),
    );
    expect(importRect.left, greaterThanOrEqualTo(0));
    expect(importRect.right, lessThanOrEqualTo(_screen.width));
    expect(importRect.top, greaterThan(titleRect.bottom));
    expect(importRect.top, greaterThan(searchRect.bottom));
    expect(importRect.overlaps(searchRect), isFalse);
    expect(importRect.overlaps(zlibraryRect), isFalse);
    expect(searchRect.overlaps(zlibraryRect), isFalse);
    expect(tester.takeException(), isNull);
    expect(find.byType(ErrorWidget), findsNothing);
    debugPrint(
      '[FB-02] render $_screen ok: books=${state.books.length}, '
      'importRect=$importRect, no overflow/overlap',
    );
  });

  testWidgets('tapping import adds a real TXT to the shelf', (tester) async {
    final temp = _tempDir();
    final bookFile = File('${temp.path}/离线导入样本.txt');
    bookFile.writeAsStringSync(
      List.filled(40, '北面的窗户把一个平静的午后收入纸上。').join('\n'),
    );
    final sdk = MemorySdk();
    final state = await _pumpLibrary(
      tester,
      sdk: sdk,
      pickBook: () async => XFile(bookFile.path),
    );
    expect(state.books, hasLength(7));
    expect(find.text('7 本'), findsOneWidget);
    debugPrint('[FB-02] before import: books=${state.books.length}');

    await _tapImport(tester, state);

    expect(state.books, hasLength(8));
    expect(state.focusedBook?.title, '离线导入样本');
    expect(state.books.where((book) => book.title == '离线导入样本'), hasLength(1));
    expect(find.text('8 本'), findsOneWidget);
    // The title is painted on the fallback cover and repeated as the caption.
    expect(find.text('离线导入样本'), findsWidgets);
    expect(find.text('已导入《离线导入样本》'), findsOneWidget);
    expect(tester.takeException(), isNull);
    debugPrint(
      '[FB-02] TXT import ok: path=${bookFile.path}, '
      'books=${state.books.length}, focused=${state.focusedBook?.hash}',
    );
  });

  testWidgets('SAF selection with an empty path is staged as EPUB bytes', (
    tester,
  ) async {
    final temp = _tempDir();
    final documents = Directory('${temp.path}/documents');
    final payload = Uint8List.fromList(
      utf8.encode('FB-02 EPUB bytes from an Android content URI'),
    );
    final sdk = _ImportSdk();
    final state = await _pumpLibrary(
      tester,
      sdk: sdk,
      documentsDirectory: () async => documents,
      // Android file_selector returns XFile.fromData; many devices expose an
      // empty path for SAF content that cannot be opened as a normal file.
      pickBook: () async =>
          XFile.fromData(payload, mimeType: 'application/epub+zip'),
    );

    await _tapImport(tester, state);

    expect(sdk.importCalls, 1);
    final stagedPath = sdk.importedPaths.single;
    final stagedFile = File(stagedPath);
    expect(stagedPath, startsWith('${documents.path}/imported_books/'));
    expect(stagedPath, endsWith('.epub'));
    expect(stagedFile.existsSync(), isTrue);
    expect(stagedFile.readAsBytesSync(), payload);
    expect(state.books, hasLength(1));
    expect(state.books.single.format, 'EPUB');
    expect(find.text('1 本'), findsOneWidget);
    expect(find.text('已导入《imported-'), findsNothing);
    expect(find.textContaining('已导入《'), findsOneWidget);
    expect(tester.takeException(), isNull);
    debugPrint(
      '[FB-02] SAF EPUB staged: $stagedPath '
      '(${payload.length} bytes), importCalls=${sdk.importCalls}',
    );
  });

  testWidgets('cancelling the picker leaves the shelf untouched', (
    tester,
  ) async {
    final sdk = _ImportSdk();
    final state = await _pumpLibrary(
      tester,
      sdk: sdk,
      pickBook: () async => null,
    );

    await _tapImport(tester, state);

    expect(sdk.importCalls, 0);
    expect(state.books, isEmpty);
    expect(find.text('已取消导入'), findsOneWidget);
    expect(find.text('当前筛选下没有书籍'), findsOneWidget);
    expect(tester.takeException(), isNull);
    debugPrint('[FB-02] picker cancelled: no import, no crash');
  });

  testWidgets('an unreadable pick reports an error without crashing', (
    tester,
  ) async {
    final temp = _tempDir();
    final sdk = _ImportSdk();
    final state = await _pumpLibrary(
      tester,
      sdk: sdk,
      pickBook: () async => XFile('${temp.path}/missing.epub'),
    );

    await _tapImport(tester, state);

    expect(sdk.importCalls, 0);
    expect(state.books, isEmpty);
    expect(find.text('导入失败：无法读取所选文件，请重新选择'), findsOneWidget);
    expect(tester.takeException(), isNull);
    debugPrint('[FB-02] unreadable pick handled: no crash');
  });

  testWidgets('native import rejection surfaces the SDK message', (
    tester,
  ) async {
    final temp = _tempDir();
    final emptyBook = File('${temp.path}/空文件.txt');
    emptyBook.writeAsStringSync('');
    final state = await _pumpLibrary(
      tester,
      sdk: MemorySdk(),
      pickBook: () async => XFile(emptyBook.path),
    );

    await _tapImport(tester, state);

    expect(state.books, hasLength(7));
    expect(state.error, '文本文件没有可阅读的内容');
    expect(find.text('导入失败：文本文件没有可阅读的内容'), findsOneWidget);
    expect(tester.takeException(), isNull);
    debugPrint(
      '[FB-02] empty TXT rejected: state.error=${state.error}, '
      'books=${state.books.length}',
    );
  });
}
