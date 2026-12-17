import 'dart:convert';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/desktop/library_page.dart';
import 'package:moyue_app/mobile/mobile_library_page.dart';
import 'package:moyue_app/mobile/mobile_today_page.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';
import 'package:moyue_app/widgets/original_book_cover.dart';

const _mobileSize = Size(390, 844);
const _desktopSize = Size(1280, 800);

// Valid 1x1 PNG image encoded in base64 for testing Image.memory rendering.
const _testCoverBase64 =
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

class _CoverAuditSdk implements MoyueSdk {
  _CoverAuditSdk(this.books);

  final List<Json> books;
  int coverCalls = 0;

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'library_list':
        return books;
      case 'library_info':
        return {
          'managed_books_dir': '/tmp/cover-audit-books',
          'local_count': books.length,
          'mapped_cloud_count': 0,
        };
      case 'auth_current_session':
        return null;
      case 'storage_book_cover':
        coverCalls++;
        return _testCoverBase64;
      default:
        throw const MoyueSdkException('unavailable', 'stubbed');
    }
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) async => const {};

  @override
  Future<void> dispose() async {}
}

List<Json> _sampleBooks() => [
  {
    'book_hash': 'cover-book-1',
    'title': '封面测试书一',
    'author': '作者甲',
    'format': 'EPUB',
    'local_path': '/tmp/book1.epub',
    'current_page': 12,
    'total_pages': 100,
    'updated_at_ms': 2000,
  },
  {
    'book_hash': 'cover-book-2',
    'title': '封面测试书二',
    'author': '作者乙',
    'format': 'EPUB',
    'local_path': '/tmp/book2.epub',
    'current_page': 5,
    'total_pages': 80,
    'updated_at_ms': 1000,
  },
];

Future<AppState> _pumpPage(
  WidgetTester tester, {
  required Size size,
  required TargetPlatform platform,
  required MoyueThemeStyle style,
  required Widget Function(AppState state) builder,
}) async {
  debugDefaultTargetPlatformOverride = platform;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = size;
  final sdk = _CoverAuditSdk(_sampleBooks());
  final state = AppState(sdk)..themeStyle = style;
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
      home: Scaffold(body: builder(state)),
    ),
  );
  await tester.pumpAndSettle();
  return state;
}

void main() {
  testWidgets(
    'MobileTodayPage renders OriginalBookCover with state for reading & recent books (editorial)',
    (tester) async {
      final state = await _pumpPage(
        tester,
        size: _mobileSize,
        platform: TargetPlatform.android,
        style: MoyueThemeStyle.editorial,
        builder: (s) => MobileTodayPage(state: s, onOpenSync: () {}),
      );

      final covers = tester
          .widgetList<OriginalBookCover>(find.byType(OriginalBookCover))
          .toList();
      // Hero card + recent book tiles.
      expect(covers.length, greaterThanOrEqualTo(3));
      for (final cover in covers) {
        expect(cover.state, same(state));
      }
      final images = tester
          .widgetList<Image>(find.byType(Image))
          .where((img) => img.image is MemoryImage)
          .toList();
      expect(images.length, greaterThanOrEqualTo(3));
      expect(
        base64Encode((images.first.image as MemoryImage).bytes),
        _testCoverBase64,
      );
    },
  );

  testWidgets(
    'MobileTodayPage renders OriginalBookCover with state for poster & recent books (avantGarde)',
    (tester) async {
      final state = await _pumpPage(
        tester,
        size: _mobileSize,
        platform: TargetPlatform.android,
        style: MoyueThemeStyle.avantGarde,
        builder: (s) => MobileTodayPage(state: s, onOpenSync: () {}),
      );

      final covers = tester
          .widgetList<OriginalBookCover>(find.byType(OriginalBookCover))
          .toList();
      expect(covers.length, greaterThanOrEqualTo(3));
      for (final cover in covers) {
        expect(cover.state, same(state));
      }
      final images = tester
          .widgetList<Image>(find.byType(Image))
          .where((img) => img.image is MemoryImage)
          .toList();
      expect(images.length, greaterThanOrEqualTo(3));
    },
  );

  testWidgets('MobileLibraryPage renders OriginalBookCover with state', (
    tester,
  ) async {
    final state = await _pumpPage(
      tester,
      size: _mobileSize,
      platform: TargetPlatform.android,
      style: MoyueThemeStyle.editorial,
      builder: (s) => MobileLibraryPage(state: s),
    );

    final covers = tester
        .widgetList<OriginalBookCover>(find.byType(OriginalBookCover))
        .toList();
    expect(covers, isNotEmpty);
    for (final cover in covers) {
      expect(cover.state, same(state));
    }
    final images = tester
        .widgetList<Image>(find.byType(Image))
        .where((img) => img.image is MemoryImage)
        .toList();
    expect(images, isNotEmpty);
  });

  testWidgets('Desktop LibraryPage renders OriginalBookCover with state', (
    tester,
  ) async {
    final state = await _pumpPage(
      tester,
      size: _desktopSize,
      platform: TargetPlatform.macOS,
      style: MoyueThemeStyle.editorial,
      builder: (s) => LibraryPage(state: s),
    );

    final covers = tester
        .widgetList<OriginalBookCover>(find.byType(OriginalBookCover))
        .toList();
    expect(covers, isNotEmpty);
    for (final cover in covers) {
      expect(cover.state, same(state));
    }
    final images = tester
        .widgetList<Image>(find.byType(Image))
        .where((img) => img.image is MemoryImage)
        .toList();
    expect(images, isNotEmpty);
  });
}
