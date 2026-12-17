import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/mobile/mobile_library_page.dart';
import 'package:moyue_app/mobile/mobile_reader_page.dart';
import 'package:moyue_app/mobile/mobile_shell.dart';
import 'package:moyue_app/mobile/mobile_sync_page.dart';
import 'package:moyue_app/mobile/mobile_today_page.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

class _SimulatedNativeSdk implements MoyueSdk {
  _SimulatedNativeSdk({
    required List<Json> books,
    this.session,
    this.cloudHashes = const [],
    this.failSaveNoteMessage,
    this.useNativeRgbaFrame = false,
  }) : _books = books.map((book) => {...book}).toList();

  final List<Json> _books;
  final Json? session;
  final List<String> cloudHashes;
  String? failSaveNoteMessage;
  final bool useNativeRgbaFrame;

  final Map<String, List<Json>> _notes = <String, List<Json>>{};
  final Map<int, String> _handles = <int, String>{};
  int _nextHandle = 0;
  int _nextNoteId = 0;
  int _page = 0;

  @override
  bool get isDemo => false;

  Json _frameFor(int page) {
    final base = <String, dynamic>{
      'page': page,
      'page_count': 6,
      'xpointer': '/body/DocFragment[${page + 1}]/p[1]',
      'fraction': (page + 1) / 6,
    };
    if (useNativeRgbaFrame) {
      // 4x4 RGBA8888 white bitmap encoded as base64, matching FFI rgba_base64.
      final pixels = Uint8List.fromList(List<int>.filled(4 * 4 * 4, 0xff));
      return {
        ...base,
        'width': 4,
        'height': 4,
        'stride': 16,
        'rgba_base64': base64Encode(pixels),
      };
    }
    return {...base, 'text': '第一段模拟正文内容，用于验证批注与错误处理。\n\n第二段模拟正文内容。'};
  }

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'library_list':
        return _books.map((book) => {...book}).toList();
      case 'library_info':
      case 'library_reconcile':
        return {
          'managed_books_dir': '/app/data/books',
          'local_count': _books
              .where((book) => book['local_path'] != null)
              .length,
          'mapped_cloud_count': cloudHashes.length,
        };
      case 'reader_list_fonts':
        return const <String>[];
      case 'auth_current_session':
        return session;
      case 'sync_pull':
        return {'books': cloudHashes.length};
      case 'storage_book_cover':
        return null;
      case 'storage_list_books':
        return {
          for (final hash in cloudHashes)
            hash: {
              'file_key': 'account/Readest/Books/$hash/title.epub',
              'keys': ['account/Readest/Books/$hash/title.epub'],
            },
        };
      case 'storage_quota':
        return {'usage': 104857600, 'quota': 2147483648};
      case 'reader_open':
        final hash = request['book_hash'] as String;
        final handle = ++_nextHandle;
        _handles[handle] = hash;
        _page = 0;
        return {
          'handle': handle,
          'page': _page,
          'page_count': 6,
          'xpointer': '/body/DocFragment[1]/p[1]',
          'fraction': 1 / 6,
          'resume_failed': false,
        };
      case 'reader_close':
        _handles.remove(request['handle']);
        return null;
      case 'reader_render_page':
        final target = request['page'] as int?;
        if (target != null) _page = target;
        return _frameFor(_page);
      case 'reader_restyle':
        return {
          'page': _page,
          'page_count': 6,
          'xpointer': '/body/DocFragment[${_page + 1}]/p[1]',
          'fraction': (_page + 1) / 6,
        };
      case 'reader_toc':
        return [
          {
            'title': '第一章 · 原生渲染',
            'page': 0,
            'level': 0,
            'xpointer': '/body/DocFragment[1]/p[1]',
          },
        ];
      case 'reader_list_notes':
        final hash = _handles[request['handle']]!;
        return List<Json>.of(_notes[hash] ?? const []);
      case 'reader_save_note':
        if (failSaveNoteMessage case final String message) {
          throw MoyueSdkException('io', message);
        }
        final hash = _handles[request['handle']]!;
        final edit = request['edit'] as Json;
        final id = edit['id'] as String? ?? 'note-${++_nextNoteId}';
        final saved = <String, dynamic>{...edit, 'id': id, 'cfi': null};
        final notes = _notes.putIfAbsent(hash, () => <Json>[]);
        final index = notes.indexWhere((note) => note['id'] == id);
        if (index == -1) {
          notes.add(saved);
        } else {
          notes[index] = saved;
        }
        return saved;
      case 'reader_delete_note':
        final hash = _handles[request['handle']]!;
        _notes[hash]?.removeWhere((note) => note['id'] == request['note_id']);
        return null;
      default:
        throw MoyueSdkException('unavailable', 'unsupported: $method');
    }
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) async =>
      _frameFor(page);

  @override
  Future<void> dispose() async => _handles.clear();
}

Future<AppState> startMobileApp(
  WidgetTester tester, {
  Size size = const Size(393, 852),
  TargetPlatform platform = TargetPlatform.iOS,
  MoyueSdk? sdk,
}) async {
  debugDefaultTargetPlatformOverride = platform;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = size;
  final state = AppState(sdk ?? MemorySdk());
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
  return state;
}

Finder keyed(String key) => find.byKey(ValueKey(key));

Future<void> tapKey(WidgetTester tester, String key) async {
  final target = keyed(key).first;
  await tester.ensureVisible(target);
  await tester.tap(target);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets(
    'M01->M02->M03->M04->M05->M06 full interactive mobile flow at 393x852',
    (tester) async {
      final state = await startMobileApp(tester);

      // M01: Today / Continue reading poster (v3 default)
      expect(find.byType(MobileShellPlaceholder), findsOneWidget);
      expect(find.byType(MobileTodayPage), findsOneWidget);
      expect(keyed('mobile-m01-v3-poster'), findsOneWidget);
      expect(keyed('mobile-nav-capsule'), findsOneWidget);
      expect(keyed('mobile-continue-reading'), findsOneWidget);

      // M02: Switch to Library, test source filters & gallery <-> spine toggle
      await tapKey(tester, 'mobile-nav-library');
      expect(find.byType(MobileLibraryPage), findsOneWidget);
      expect(keyed('mobile-staggered-gallery'), findsOneWidget);
      expect(state.shelfViewMode, ShelfViewMode.staggeredGallery);

      expect(keyed('mobile-unified-library-status'), findsOneWidget);
      expect(find.text('墨阅云统一书库'), findsOneWidget);
      await tapKey(tester, 'mobile-source-downloaded');
      expect(find.text('4 本'), findsOneWidget);
      await tapKey(tester, 'mobile-source-cloud');
      expect(find.text('7 本'), findsOneWidget);
      await tapKey(tester, 'mobile-source-localOnly');
      expect(find.text('0 本'), findsOneWidget);
      expect(find.text('仅本地筛选下没有书籍'), findsOneWidget);
      await tapKey(tester, 'mobile-source-all');
      expect(find.text('7 本'), findsOneWidget);

      await tapKey(tester, 'mobile-shelf-toggle');
      expect(state.shelfViewMode, ShelfViewMode.spineRack);
      expect(keyed('mobile-spine-rack'), findsOneWidget);
      await tapKey(tester, 'mobile-shelf-toggle');
      expect(keyed('mobile-staggered-gallery'), findsOneWidget);

      // Tap book directly to enter M03 reader (floating capsule auto-hides)
      await tapKey(tester, 'mobile-gallery-demo-0');
      expect(find.byType(MobileReaderPage), findsOneWidget);
      expect(keyed('mobile-nav-capsule'), findsNothing);
      expect(state.activeBook?.hash, 'demo-0');

      // M03: Edge tap page turning (next & prev)
      final initialPage = state.position!.page;
      await tester.tap(keyed('mobile-reader-next-zone'));
      await tester.pumpAndSettle();
      expect(state.position!.page, initialPage + 1);

      await tester.tap(keyed('mobile-reader-prev-zone'));
      await tester.pumpAndSettle();
      expect(state.position!.page, initialPage);

      // Center tap reveals top & bottom reader chrome
      await tester.tapAt(const Offset(196, 426));
      await tester.pumpAndSettle();
      expect(keyed('mobile-reader-topbar'), findsOneWidget);
      expect(keyed('mobile-reader-bottombar'), findsOneWidget);

      // M04: Open typography & paper drawer, hot-switch v3 <-> v2 & paper
      await tapKey(tester, 'mobile-action-typography');
      expect(keyed('mobile-typography-sheet'), findsOneWidget);

      final initialFontSize = state.fontSize;
      await tapKey(tester, 'mobile-font-increase');
      expect(state.fontSize, greaterThan(initialFontSize));

      await tapKey(tester, 'mobile-paper-beige');
      expect(state.paper, ReaderPaper.beige);

      await tapKey(tester, 'mobile-theme-v2');
      expect(state.themeStyle, MoyueThemeStyle.editorial);
      final v2Tokens = Theme.of(
        tester.element(keyed('mobile-typography-sheet')),
      ).extension<MoyueThemeTokens>()!;
      expect(v2Tokens.accent, const Color(0xff2563eb));

      await tapKey(tester, 'mobile-paper-obsidian');
      expect(state.paper, ReaderPaper.obsidian);

      await tapKey(tester, 'mobile-theme-v3');
      expect(state.themeStyle, MoyueThemeStyle.avantGarde);
      final v3Tokens = Theme.of(
        tester.element(keyed('mobile-typography-sheet')),
      ).extension<MoyueThemeTokens>()!;
      expect(v3Tokens.accent, const Color(0xffff4d00));

      await tapKey(tester, 'mobile-paper-plaster');
      expect(state.paper, ReaderPaper.plaster);

      await tapKey(tester, 'mobile-typography-close');
      expect(keyed('mobile-typography-sheet'), findsNothing);

      // M05: Trigger highlight & annotation toolbar via long-press, translate & save note
      await tester.tapAt(const Offset(196, 426)); // hide chrome first
      await tester.pumpAndSettle();

      await tester.longPress(keyed('mobile-reader-paragraph-0'));
      await tester.pumpAndSettle();
      expect(keyed('mobile-selection-toolbar'), findsOneWidget);

      await tapKey(tester, 'mobile-tool-highlight');
      expect(find.text('已高亮'), findsOneWidget);

      await tapKey(tester, 'mobile-tool-translate');
      expect(keyed('mobile-translation-card'), findsOneWidget);
      expect(state.translationResult, '光的边界');

      await tapKey(tester, 'mobile-tool-annotate');
      expect(keyed('mobile-inline-note-composer'), findsOneWidget);
      await tester.enterText(keyed('mobile-note-input'), '移动端石膏纸面批注');
      await tapKey(tester, 'mobile-note-save');
      expect(state.notes.single.note, '移动端石膏纸面批注');
      expect(keyed('mobile-saved-notes'), findsOneWidget);
      expect(find.text('移动端石膏纸面批注'), findsOneWidget);

      await tapKey(tester, 'mobile-tool-close');

      // Exit M03 back to M02, open M06 from the navigation bar
      await tester.tapAt(const Offset(196, 426));
      await tester.pumpAndSettle();
      await tapKey(tester, 'mobile-reader-back');
      expect(find.byType(MobileLibraryPage), findsOneWidget);
      expect(keyed('mobile-nav-capsule'), findsOneWidget);

      expect(keyed('mobile-library-qr'), findsNothing);
      await tapKey(tester, 'mobile-nav-sync');
      expect(find.byType(MobileSyncPage), findsOneWidget);
      expect(keyed('mobile-sync-topology'), findsOneWidget);
      expect(state.quota?.quota, 104_857_600);
      expect(find.text('30.0 MiB'), findsOneWidget);
      expect(find.text('总容量 100.0 MiB'), findsOneWidget);
      expect(find.text('剩余 70.0 MiB'), findsOneWidget);
      expect(find.text('Kindle'), findsOneWidget);
      expect(find.text('桌面端'), findsOneWidget);
      expect(find.text('移动端'), findsOneWidget);
      expect(keyed('mobile-qr-viewfinder'), findsNothing);

      // Cloud sync trigger
      await tapKey(tester, 'mobile-sync-now');
      expect(state.syncStatus, contains('模拟同步完成'));

      await tapKey(tester, 'auth-submit');
      expect(find.text('请输入邮箱和密码'), findsOneWidget);
      expect(find.byIcon(Icons.error_outline), findsOneWidget);

      await tester.ensureVisible(keyed('auth-mode'));
      await tester.tap(find.text('注册'));
      await tester.pumpAndSettle();
      expect(keyed('auth-feedback'), findsNothing);
      expect(find.text('注册账号'), findsOneWidget);
      await tester.tap(find.text('登录'));
      await tester.pumpAndSettle();
      await tester.enterText(keyed('auth-email'), 'mobile@moyue.test');
      await tester.enterText(keyed('auth-password'), 'secret123');
      await tapKey(tester, 'auth-submit');
      expect(state.session?.email, 'mobile@moyue.test');
      expect(find.byIcon(Icons.check_circle_outline), findsOneWidget);
      expect(keyed('mobile-pair-code-input'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M01–M06 render without overflow or errors in both v3 and v2 at 393x852',
    (tester) async {
      final state = await startMobileApp(
        tester,
        size: const Size(393, 852),
        platform: TargetPlatform.android,
      );

      for (final theme in MoyueThemeStyle.values) {
        state.setThemeStyle(theme);
        await tester.pumpAndSettle();

        // M01
        await tapKey(tester, 'mobile-nav-today');
        expect(
          keyed(
            theme == MoyueThemeStyle.avantGarde
                ? 'mobile-m01-v3-poster'
                : 'mobile-m01-v2-hero',
          ),
          findsOneWidget,
        );
        expect(tester.takeException(), isNull);

        // M02 (both spine rack & staggered gallery)
        await tapKey(tester, 'mobile-nav-library');
        state.setShelfViewMode(ShelfViewMode.spineRack);
        await tester.pumpAndSettle();
        expect(keyed('mobile-spine-rack'), findsOneWidget);
        expect(tester.takeException(), isNull);

        state.setShelfViewMode(ShelfViewMode.staggeredGallery);
        await tester.pumpAndSettle();
        expect(keyed('mobile-staggered-gallery'), findsOneWidget);
        expect(tester.takeException(), isNull);

        // M06
        await tapKey(tester, 'mobile-nav-sync');
        expect(keyed('mobile-sync-topology'), findsOneWidget);
        expect(keyed('mobile-qr-viewfinder'), findsNothing);
        expect(tester.takeException(), isNull);

        // M03 + M04 + M05
        await tapKey(tester, 'mobile-nav-today');
        await tapKey(tester, 'mobile-continue-reading');
        expect(find.byType(MobileReaderPage), findsOneWidget);
        expect(tester.takeException(), isNull);

        await tester.tapAt(const Offset(196, 426));
        await tester.pumpAndSettle();
        await tapKey(tester, 'mobile-action-typography');
        expect(keyed('mobile-typography-sheet'), findsOneWidget);
        expect(tester.takeException(), isNull);
        await tapKey(tester, 'mobile-typography-close');

        await tapKey(tester, 'mobile-action-notes');
        expect(keyed('mobile-selection-toolbar'), findsOneWidget);
        await tapKey(tester, 'mobile-tool-annotate');
        await tester.enterText(
          keyed('mobile-note-input'),
          '主题 ${theme.name} 批注',
        );
        await tapKey(tester, 'mobile-note-save');
        expect(keyed('mobile-saved-notes'), findsOneWidget);
        expect(tester.takeException(), isNull);
        await tapKey(tester, 'mobile-tool-close');

        await tester.tapAt(const Offset(196, 426));
        await tester.pumpAndSettle();
        await tapKey(tester, 'mobile-reader-back');
        expect(tester.takeException(), isNull);
      }
    },
  );

  testWidgets(
    'Case 1: native rgba_base64 bitmap frame supports M05 annotation & echo',
    (tester) async {
      final sdk = _SimulatedNativeSdk(
        useNativeRgbaFrame: true,
        books: [
          {
            'book_hash': 'native-rgba-1',
            'title': '原生排版样本',
            'author': '陈墨',
            'format': 'EPUB',
            'local_path': '/books/native-rgba-1.epub',
            'current_page': 1,
            'total_pages': 6,
          },
        ],
      );
      final state = await startMobileApp(tester, sdk: sdk);

      // Open book from M01 and confirm native RGBA pixel frame (no text).
      await tapKey(tester, 'mobile-continue-reading');
      expect(find.byType(MobileReaderPage), findsOneWidget);
      expect(state.frame?.pixels, isNotNull);
      expect(state.frame?.text, isNull);
      expect(keyed('mobile-reader-native-page'), findsOneWidget);
      expect(find.byType(RawImage), findsOneWidget);

      // Trigger M05 via chrome action button on native bitmap frame.
      await tester.tapAt(const Offset(196, 426));
      await tester.pumpAndSettle();
      await tapKey(tester, 'mobile-action-notes');
      expect(keyed('mobile-selection-toolbar'), findsOneWidget);

      await tapKey(tester, 'mobile-tool-highlight');
      expect(find.text('已高亮'), findsOneWidget);

      await tapKey(tester, 'mobile-tool-annotate');
      expect(keyed('mobile-inline-note-composer'), findsOneWidget);
      await tester.enterText(keyed('mobile-note-input'), '原生位图帧批注回显测试');
      await tapKey(tester, 'mobile-note-save');

      expect(state.notes.single.note, '原生位图帧批注回显测试');
      expect(keyed('mobile-inline-note-composer'), findsNothing);
      expect(keyed('mobile-saved-notes'), findsOneWidget);
      expect(find.text('原生位图帧批注回显测试'), findsOneWidget);

      // Dismiss toolbar and verify long-press on native bitmap re-opens M05.
      await tapKey(tester, 'mobile-tool-close');
      expect(keyed('mobile-selection-toolbar'), findsNothing);
      await tester.longPress(keyed('mobile-reader-native-page'));
      await tester.pumpAndSettle();
      expect(keyed('mobile-selection-toolbar'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'Case 2: failed note save preserves draft, keeps composer open, and shows inline error',
    (tester) async {
      final sdk = _SimulatedNativeSdk(
        useNativeRgbaFrame: true,
        failSaveNoteMessage: '写入本地批注数据库失败',
        books: [
          {
            'book_hash': 'note-error-book',
            'title': '批注容错样本',
            'author': '林深',
            'format': 'EPUB',
            'local_path': '/books/note-error-book.epub',
            'current_page': 2,
            'total_pages': 6,
          },
        ],
      );
      final state = await startMobileApp(tester, sdk: sdk);

      await tapKey(tester, 'mobile-continue-reading');
      await tester.longPress(keyed('mobile-reader-native-page'));
      await tester.pumpAndSettle();
      await tapKey(tester, 'mobile-tool-annotate');
      expect(keyed('mobile-inline-note-composer'), findsOneWidget);

      const draft = '尚未保存成功的重要批注草稿';
      await tester.enterText(keyed('mobile-note-input'), draft);
      await tapKey(tester, 'mobile-note-save');

      // Composer remains open, draft is preserved, and readable error is shown in-place.
      expect(state.error, '写入本地批注数据库失败');
      expect(state.notes, isEmpty);
      expect(keyed('mobile-inline-note-composer'), findsOneWidget);
      expect(keyed('mobile-note-error'), findsOneWidget);
      expect(find.text('写入本地批注数据库失败'), findsOneWidget);
      final inputWidget = tester.widget<TextField>(keyed('mobile-note-input'));
      expect(inputWidget.controller?.text, draft);
      expect(state.noteDraft, draft);

      // Retry after transient failure resolves: saves, clears draft, closes composer.
      sdk.failSaveNoteMessage = null;
      await tapKey(tester, 'mobile-note-save');
      expect(state.error, isNull);
      expect(state.notes.single.note, draft);
      expect(keyed('mobile-inline-note-composer'), findsNothing);
      expect(keyed('mobile-saved-notes'), findsOneWidget);
      expect(find.text(draft), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'Case 3: logged-in library source filter distinguishes local-only, cloud-only, and synced books',
    (tester) async {
      final sdk = _SimulatedNativeSdk(
        cloudHashes: const ['book-cloud-only', 'book-both-synced'],
        session: {
          'user_id': 'user-42',
          'email': 'signedin@moyue.test',
          'expires_at_ms': 4102444800000,
        },
        books: [
          {
            'book_hash': 'book-local-only',
            'title': '仅本地导入书',
            'author': '作者甲',
            'format': 'EPUB',
            'local_path': '/books/local-only.epub',
            'current_page': 2,
            'total_pages': 10,
            'updated_at_ms': DateTime(2026, 12, 6, 10).millisecondsSinceEpoch,
          },
          {
            'book_hash': 'book-cloud-only',
            'title': '仅云端同步书',
            'author': '作者乙',
            'format': 'EPUB',
            'local_path': null,
            'metadata_json': jsonEncode({'source': 'cloud'}),
            'current_page': 5,
            'total_pages': 20,
            'updated_at_ms': DateTime(2026, 12, 7, 10).millisecondsSinceEpoch,
          },
          {
            'book_hash': 'book-both-synced',
            'title': '两端均有书',
            'author': '作者丙',
            'format': 'EPUB',
            'local_path': '/books/synced.epub',
            'metadata_json': jsonEncode({
              'cloud_synced': true,
              'synced_at_ms': DateTime(2026, 12, 8, 9).millisecondsSinceEpoch,
            }),
            'current_page': 3,
            'total_pages': 12,
            'updated_at_ms': DateTime(2026, 12, 8, 10).millisecondsSinceEpoch,
          },
        ],
      );
      final state = await startMobileApp(tester, sdk: sdk);
      expect(state.session?.email, 'signedin@moyue.test');

      // Also verify M01 dynamic stats reflect actual 3 books (10 pages -> 20 min, 3 distinct days).
      expect(tester.widget<Text>(keyed('mobile-stat-minutes')).data, '20');
      expect(tester.widget<Text>(keyed('mobile-stat-days')).data, '3');
      expect(tester.widget<Text>(keyed('mobile-stat-books')).data, '3/3');

      await tapKey(tester, 'mobile-nav-library');
      // The gallery is the default shelf, so card keys are already visible.
      expect(keyed('mobile-staggered-gallery'), findsOneWidget);

      // 全部: all 3 books
      expect(find.text('3 本'), findsOneWidget);
      expect(keyed('mobile-gallery-book-local-only'), findsOneWidget);
      expect(keyed('mobile-gallery-book-cloud-only'), findsOneWidget);
      expect(keyed('mobile-gallery-book-both-synced'), findsOneWidget);

      // 已下载: local-only + both (excludes cloud-only)
      await tapKey(tester, 'mobile-source-downloaded');
      expect(find.text('2 本'), findsOneWidget);
      expect(keyed('mobile-gallery-book-local-only'), findsOneWidget);
      expect(keyed('mobile-gallery-book-both-synced'), findsOneWidget);
      expect(keyed('mobile-gallery-book-cloud-only'), findsNothing);
      expect(keyed('cloud-upload-book-local-only'), findsOneWidget);
      expect(keyed('cloud-download-book-cloud-only'), findsNothing);

      // 墨阅云: cloud-only + both (must exclude local-only even while logged in!)
      await tapKey(tester, 'mobile-source-cloud');
      expect(find.text('2 本'), findsOneWidget);
      expect(keyed('mobile-gallery-book-cloud-only'), findsOneWidget);
      expect(keyed('mobile-gallery-book-both-synced'), findsOneWidget);
      expect(keyed('mobile-gallery-book-local-only'), findsNothing);
      expect(keyed('cloud-download-book-cloud-only'), findsOneWidget);
      expect(find.text('仅云端'), findsOneWidget);

      // 仅本地: local-only without a 墨阅云 copy
      await tapKey(tester, 'mobile-source-localOnly');
      expect(find.text('1 本'), findsOneWidget);
      expect(keyed('mobile-gallery-book-local-only'), findsOneWidget);
      expect(keyed('mobile-gallery-book-both-synced'), findsNothing);
      expect(keyed('mobile-gallery-book-cloud-only'), findsNothing);

      // Back to 全部
      await tapKey(tester, 'mobile-source-all');
      expect(find.text('3 本'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M01 reading stats derive dynamically from AppState across v3 and v2 themes',
    (tester) async {
      // Empty library -> shows 0 minutes, 0 days, 0/0 books, 0% goal (no hardcoded 42 / 12).
      final emptySdk = _SimulatedNativeSdk(books: const []);
      final emptyState = await startMobileApp(tester, sdk: emptySdk);
      expect(tester.widget<Text>(keyed('mobile-stat-minutes')).data, '0');
      expect(tester.widget<Text>(keyed('mobile-stat-days')).data, '0');
      expect(tester.widget<Text>(keyed('mobile-stat-books')).data, '0/0');
      expect(find.text('42'), findsNothing);
      expect(find.text('12'), findsNothing);

      emptyState.setThemeStyle(MoyueThemeStyle.editorial);
      await tester.pumpAndSettle();
      expect(tester.widget<Text>(keyed('mobile-stat-goal-percent')).data, '0%');
      expect(find.text('已读 0 分钟 · 目标 45 分钟'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
}
