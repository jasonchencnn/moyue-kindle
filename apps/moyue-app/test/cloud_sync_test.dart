import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/state/app_state.dart';

const _hash = '0123456789abcdef0123456789abcdef';
const _key = 'user/Readest/Books/$_hash/Cloud title.epub';

class _CloudSdk extends MemorySdk {
  _CloudSdk({
    this.localPath,
    this.hasCloudFile = true,
    this.managedDir,
    this.extraReconciledBook,
  });

  String? localPath;
  bool hasCloudFile;
  final Directory? managedDir;
  final Json? extraReconciledBook;
  bool _reconciledExtra = false;
  int usedBytes = 1500;
  bool failQuota = false;
  bool failUpload = false;
  final calls = <String>[];
  final download = Completer<void>();
  Json? lastStyle;

  String get _managedPath => managedDir == null
      ? '/app/data/books'
      : '${managedDir!.path}${Platform.pathSeparator}books';

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    calls.add(method);
    switch (method) {
      case 'library_list':
        return [
          {
            'book_hash': _hash,
            'title': '云端测试书',
            'author': '',
            'format': 'EPUB',
            'local_path': localPath,
            if (hasCloudFile) 'file_key': _key,
          },
          if (_reconciledExtra && extraReconciledBook != null)
            extraReconciledBook!,
        ];
      case 'library_info':
        return {
          'managed_books_dir': _managedPath,
          'local_count':
              (localPath != null ? 1 : 0) + (_reconciledExtra ? 1 : 0),
          'mapped_cloud_count': hasCloudFile ? 1 : 0,
        };
      case 'library_reconcile':
        if (extraReconciledBook != null) _reconciledExtra = true;
        return {
          'managed_books_dir': _managedPath,
          'local_count':
              (localPath != null ? 1 : 0) + (_reconciledExtra ? 1 : 0),
          'mapped_cloud_count': hasCloudFile ? 1 : 0,
        };
      case 'reader_list_fonts':
        return const <String>[];
      case 'auth_current_session':
        return {'user_id': 'user', 'expires_at_ms': 4102444800000};
      case 'sync_pull':
      case 'sync_now':
      case 'sync_push_book':
        return {'books': 1};
      case 'storage_list_books':
        return {
          if (hasCloudFile)
            _hash: {
              'file_key': _key,
              'keys': [_key],
            },
        };
      case 'storage_quota':
        if (failQuota) {
          throw const MoyueSdkException('network', '刷新容量失败');
        }
        return {'usedBytes': usedBytes, 'quotaBytes': 3000};
      case 'storage_download_book':
        expect(request['file_key'], _key);
        await download.future;
        final booksDir = Directory(_managedPath);
        await booksDir.create(recursive: true);
        localPath =
            '${booksDir.path}${Platform.pathSeparator}${request['book_hash']}.epub';
        await File(localPath!).writeAsString('book contents');
        return localPath;
      case 'storage_upload_book':
        if (failUpload) {
          throw const MoyueSdkException(
            'insufficient_storage_quota',
            'Insufficient storage quota',
            status: 403,
          );
        }
        hasCloudFile = true;
        usedBytes = 1800;
        return _key;
      case 'storage_upload_cover':
        return null;
      case 'storage_delete_file':
        expect(request['file_key'], _key);
        hasCloudFile = false;
        usedBytes = 0;
        return null;
      case 'reader_open':
      case 'reader_restyle':
        lastStyle = request['style'] as Json;
        return {'handle': 1, 'page': 0};
      case 'reader_render_page':
        return {
          'text': '正文',
          'page': 0,
          'page_count': 1,
          'xpointer': '/body/p[1]',
          'fraction': 1.0,
        };
      case 'reader_toc':
      case 'reader_list_notes':
        return [];
      default:
        throw StateError('Unexpected request: $method');
    }
  }
}

void main() {
  late Directory directory;

  setUp(() async {
    directory = await Directory.systemTemp.createTemp('moyue-cloud-test-');
  });
  tearDown(() => directory.delete(recursive: true));

  test('cloud-only book downloads to app storage before opening', () async {
    final sdk = _CloudSdk(managedDir: directory);
    final state = AppState(sdk, dataDirectory: directory);
    addTearDown(state.dispose);
    await state.initialize();
    final book = state.books.single;
    expect(state.bookSource(book), '仅云端（点击下载）');
    state.setReaderViewport(540, 710, 2.0, spread: false);

    final pending = state.openBook(book);
    while (state.transferStatus == null) {
      await Future<void>.delayed(Duration.zero);
    }
    expect(state.transferStatus, contains('正在下载'));
    expect(sdk.calls, isNot(contains('reader_open')));
    sdk.download.complete();
    await pending;

    expect(state.section, AppSection.reader);
    expect(state.bookSource(state.activeBook!), '本地+云端已映射');
    expect(state.transferStatus, isNull);
    expect(sdk.lastStyle, containsPair('width', 1080));
    expect(sdk.lastStyle, containsPair('height', 1420));
    expect(sdk.lastStyle, containsPair('dpi', 192));
    expect(sdk.lastStyle, containsPair('font_size_px', 44));
    expect(
      sdk.localPath,
      endsWith('books${Platform.pathSeparator}$_hash.epub'),
    );
    expect(await File(sdk.localPath!).exists(), isTrue);
  });

  test(
    'one-click download fetches a cloud-only book without opening it',
    () async {
      final sdk = _CloudSdk(managedDir: directory);
      final state = AppState(sdk, dataDirectory: directory);
      addTearDown(state.dispose);
      await state.initialize();
      final book = state.books.single;
      expect(state.bookSource(book), '仅云端（点击下载）');

      final pending = state.downloadBook(book);
      while (!sdk.calls.contains('storage_download_book')) {
        await Future<void>.delayed(Duration.zero);
      }
      sdk.download.complete();
      await pending;

      expect(state.section, AppSection.library);
      expect(state.bookSource(state.books.single), '本地+云端已映射');
      expect(state.error, isNull);
      expect(await File(sdk.localPath!).exists(), isTrue);
    },
  );

  test(
    'manual sync, file upload and deletion refresh quota and source',
    () async {
      final sdk = _CloudSdk(
        localPath: '/books/local.epub',
        hasCloudFile: false,
      );
      final state = AppState(sdk, dataDirectory: directory);
      addTearDown(state.dispose);
      await state.initialize();

      expect(state.bookSource(state.books.single), '仅本地');
      expect(state.quota!.remaining, 1500);
      await state.syncAllLocalBooks();
      expect(state.error, isNull);
      expect(state.bookSource(state.books.single), '本地+云端已映射');
      expect(state.quota!.usage, 1800);
      expect(
        sdk.calls,
        containsAllInOrder([
          'storage_upload_book',
          'sync_push_book',
          'storage_quota',
        ]),
      );

      sdk.usedBytes = 1900;
      await state.syncNow();
      expect(state.quota!.usage, 1900);
      await state.deleteCloudBook(state.books.single);
      expect(state.quota!.usage, 0);
      expect(state.quota!.remaining, 3000);
      expect(state.bookSource(state.books.single), '仅本地');
    },
  );

  test('a quota refresh error preserves the actual upload failure', () async {
    final sdk = _CloudSdk(localPath: '/books/local.epub', hasCloudFile: false);
    final state = AppState(sdk, dataDirectory: directory);
    addTearDown(state.dispose);
    await state.initialize();
    sdk.failQuota = sdk.failUpload = true;

    await state.syncAllLocalBooks();

    expect(state.error, contains('云空间不足'));
    expect(state.syncStatus, contains('容量刷新失败'));
    expect(state.quota!.usage, 1500);
    expect(
      sdk.calls.where((call) => call == 'storage_upload_book'),
      hasLength(1),
    );
    expect(sdk.calls, isNot(contains('sync_push_book')));
  });

  for (final (platform, size, tab) in [
    (TargetPlatform.macOS, const Size(1440, 900), 'nav-cloud'),
    (TargetPlatform.iOS, const Size(393, 852), 'mobile-nav-sync'),
  ]) {
    testWidgets(
      'quota rejection is visible in the ${platform.name} cloud page',
      (tester) async {
        final sdk = _CloudSdk(
          localPath: '/books/local.epub',
          hasCloudFile: false,
        )..failUpload = true;
        final state = AppState(sdk);
        debugDefaultTargetPlatformOverride = platform;
        tester.view
          ..devicePixelRatio = 1
          ..physicalSize = size;
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox());
          state.dispose();
          debugDefaultTargetPlatformOverride = null;
          tester.view
            ..resetPhysicalSize()
            ..resetDevicePixelRatio();
        });
        await tester.pumpWidget(MoyueApp(state: state));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(ValueKey(tab)));
        await tester.pumpAndSettle();
        await state.syncAllLocalBooks();
        await tester.pumpAndSettle();
        expect(find.textContaining('《云端测试书》云空间不足'), findsOneWidget);
        expect(state.quota?.usage, 1500);
      },
    );
  }

  test(
    'auto sync defaults off and persists both directions of switch linkage',
    () async {
      final state = AppState(_CloudSdk(), dataDirectory: directory);
      addTearDown(state.dispose);
      await state.initialize();
      expect(state.autoSyncBooks, isFalse);
      expect(state.autoSyncProgress, isFalse);
      await state.setAutoSyncBooks(true);
      expect(state.autoSyncBooks && state.autoSyncProgress, isTrue);

      final reopened = AppState(_CloudSdk(), dataDirectory: directory);
      addTearDown(reopened.dispose);
      await reopened.initialize();
      expect(reopened.autoSyncBooks && reopened.autoSyncProgress, isTrue);
      await reopened.setAutoSyncProgress(false);
      expect(reopened.autoSyncBooks, isFalse);
      expect(reopened.autoSyncProgress, isFalse);
    },
  );

  test(
    'restart preserves managed local books and cloud mappings across relaunch',
    () async {
      final sdk = _CloudSdk(
        managedDir: directory,
        extraReconciledBook: {
          'book_hash': 'fedcba9876543210fedcba9876543210',
          'title': '重启找回的本地书',
          'author': '本地作者',
          'format': 'EPUB',
          'local_path':
              '${directory.path}${Platform.pathSeparator}books${Platform.pathSeparator}fedcba9876543210fedcba9876543210.epub',
        },
      );
      final first = AppState(sdk, dataDirectory: directory);
      await first.initialize();
      expect(
        first.managedBooksPath,
        '${directory.path}${Platform.pathSeparator}books',
      );
      expect(first.localBookCount, 0);
      expect(first.mappedCloudBookCount, 1);

      sdk.download.complete();
      await first.openBook(first.books.single);
      expect(first.bookSource(first.activeBook!), '本地+云端已映射');
      first.dispose();

      // Reopen a fresh AppState against the same managed book state.
      final restarted = AppState(sdk, dataDirectory: directory);
      addTearDown(restarted.dispose);
      await restarted.initialize();
      expect(restarted.localBookCount, 1);
      expect(restarted.mappedCloudBookCount, 1);
      expect(restarted.bookSource(restarted.books.single), '本地+云端已映射');
      expect(restarted.books.single.localPath, sdk.localPath);
      await restarted.openBook(restarted.books.single);
      expect(restarted.section, AppSection.reader);

      // Reconcile discovers an extra local book and distinguishes its mapping badge.
      await restarted.reconcileLibrary();
      expect(restarted.localBookCount, 2);
      expect(restarted.mappedCloudBookCount, 1);
      final localOnly = restarted.books.firstWhere(
        (b) => b.title == '重启找回的本地书',
      );
      expect(restarted.bookSource(localOnly), '仅本地');
    },
  );

  testWidgets(
    'desktop cloud page shows managed library card, opens Finder, and reconciles',
    (tester) async {
      const libraryChannel = MethodChannel('moyue/library');
      final messenger = tester.binding.defaultBinaryMessenger;
      String? openedPath;
      messenger.setMockMethodCallHandler(libraryChannel, (call) async {
        expect(call.method, 'openLibraryDirectory');
        openedPath = (call.arguments as Map)['path'] as String;
        return true;
      });
      addTearDown(
        () => messenger.setMockMethodCallHandler(libraryChannel, null),
      );

      final sdk = _CloudSdk(
        localPath:
            '${directory.path}${Platform.pathSeparator}books${Platform.pathSeparator}$_hash.epub',
        hasCloudFile: true,
        managedDir: directory,
        extraReconciledBook: {
          'book_hash': 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
          'title': '对账新增书',
          'author': '',
          'format': 'TXT',
          'local_path':
              '${directory.path}${Platform.pathSeparator}books${Platform.pathSeparator}aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.txt',
        },
      );
      final state = AppState(sdk);
      debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
      tester.view
        ..devicePixelRatio = 1
        ..physicalSize = const Size(1440, 900);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox());
        state.dispose();
        debugDefaultTargetPlatformOverride = null;
        tester.view
          ..resetPhysicalSize()
          ..resetDevicePixelRatio();
      });

      await tester.pumpWidget(MoyueApp(state: state));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('nav-cloud')));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('managed-library-card')), findsOneWidget);
      expect(find.textContaining('已关联本地书 1 本'), findsOneWidget);
      expect(find.textContaining('已映射云端书 1 本'), findsOneWidget);

      await tester.tap(find.byKey(const Key('open-managed-library-dir')));
      await tester.pumpAndSettle();
      expect(openedPath, state.managedBooksPath);
      expect(find.text('已在访达中打开本地书库目录'), findsOneWidget);

      await tester.tap(find.byKey(const Key('reconcile-library')));
      await tester.pumpAndSettle();
      expect(sdk.calls, contains('library_reconcile'));
      expect(find.textContaining('已关联本地书 2 本'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  for (final width in [375.0, 390.0, 430.0]) {
    testWidgets(
      'mobile sync page managed library card fits at ${width.toInt()} px and copies path fallback',
      (tester) async {
        const libraryChannel = MethodChannel('moyue/library');
        final messenger = tester.binding.defaultBinaryMessenger;
        messenger.setMockMethodCallHandler(libraryChannel, (_) async => false);
        String? copiedText;
        messenger.setMockMethodCallHandler(SystemChannels.platform, (
          call,
        ) async {
          if (call.method == 'Clipboard.setData') {
            copiedText = (call.arguments as Map)['text'] as String;
          }
          return null;
        });
        addTearDown(() {
          messenger.setMockMethodCallHandler(libraryChannel, null);
          messenger.setMockMethodCallHandler(SystemChannels.platform, null);
        });

        final sdk = _CloudSdk(
          localPath:
              '${directory.path}${Platform.pathSeparator}books${Platform.pathSeparator}$_hash.epub',
          hasCloudFile: true,
          managedDir: directory,
        );
        final state = AppState(sdk);
        debugDefaultTargetPlatformOverride = TargetPlatform.android;
        tester.view
          ..devicePixelRatio = 1
          ..physicalSize = Size(width, 852);
        addTearDown(() async {
          await tester.pumpWidget(const SizedBox());
          state.dispose();
          debugDefaultTargetPlatformOverride = null;
          tester.view
            ..resetPhysicalSize()
            ..resetDevicePixelRatio();
        });

        await tester.pumpWidget(MoyueApp(state: state));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('mobile-nav-sync')));
        await tester.pumpAndSettle();

        final openBtn = find.byKey(const Key('open-managed-library-dir'));
        await tester.ensureVisible(openBtn);
        await tester.pumpAndSettle();
        await tester.tap(openBtn);
        await tester.pumpAndSettle();

        expect(copiedText, state.managedBooksPath);
        expect(find.text('已复制本地书库路径'), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );
  }
}
