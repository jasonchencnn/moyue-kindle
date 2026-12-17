import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/mobile/mobile_library_page.dart';
import 'package:moyue_app/mobile/mobile_reader_page.dart';
import 'package:moyue_app/mobile/mobile_shell.dart';
import 'package:moyue_app/state/app_state.dart';

/// Android reference phone: 393x852 logical pixels at 3.0 dpr.
const _logicalWidth = 393.0;
const _logicalHeight = 852.0;
const _dpr = 3.0;
const _statusBar = 24.0;
const _navigationBar = 24.0;

class _RecordingSdk extends MemorySdk {
  final calls = <String>[];
  Json? firstStyle;
  int openCount = 0;

  /// When set, the first [reader_render_page] waits for it once.
  Completer<void>? renderGate;
  Completer<void>? wordsGate;

  @override
  bool get isDemo => false;

  static final books = <Json>[
    {
      'book_hash': 'android-book-1',
      'title': '光的边界',
      'author': '林照',
      'format': 'EPUB',
      'local_path': '/books/light.epub',
      'current_page': 3,
      'total_pages': 18,
    },
    {
      'book_hash': 'android-book-2',
      'title': '夜航手记',
      'author': '许归舟',
      'format': 'EPUB',
      'local_path': '/books/night.epub',
      'current_page': 1,
      'total_pages': 18,
    },
  ];

  @override
  Future<Object?> call(String operation, [Json request = const {}]) async {
    calls.add(operation);
    switch (operation) {
      case 'library_list':
        return [for (final book in books) Map<String, dynamic>.from(book)];
      case 'library_info':
        return {'managed_books_dir': '/books'};
      case 'reader_open':
        openCount++;
        firstStyle ??= Map<String, dynamic>.from(request['style'] as Json);
        // The in-memory demo reader supplies pages and words without touching
        // the file system inside the widget test's fake async zone.
        return super.call('reader_open', {
          'book_hash': 'demo-0',
          'style': request['style'],
        });
      case 'reader_render_page':
        if (renderGate case final gate?) {
          renderGate = null;
          await gate.future;
        }
      case 'reader_page_words':
        if (wordsGate case final gate?) await gate.future;
    }
    final result = await super.call(operation, request);
    if (operation == 'reader_render_page' && result is Json) {
      // Native frames carry RGBA pixels; the word layer is only requested for
      // those pages, so give the in-memory reader a tiny bitmap.
      result['width'] = 8;
      result['height'] = 8;
      result['stride'] = 32;
      result['pixels'] = Uint8List(8 * 8 * 4);
    }
    return result;
  }
}

Future<AppState> _startAndroidApp(
  WidgetTester tester,
  _RecordingSdk sdk,
) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.android;
  tester.view
    ..devicePixelRatio = _dpr
    ..physicalSize = const Size(_logicalWidth * _dpr, _logicalHeight * _dpr)
    ..padding = FakeViewPadding(
      top: _statusBar * _dpr,
      bottom: _navigationBar * _dpr,
    )
    ..viewPadding = FakeViewPadding(
      top: _statusBar * _dpr,
      bottom: _navigationBar * _dpr,
    );
  final state = AppState(sdk);
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    debugDefaultTargetPlatformOverride = null;
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio()
      ..resetPadding()
      ..resetViewPadding();
  });
  await tester.pumpWidget(MoyueApp(state: state));
  await tester.pumpAndSettle();
  return state;
}

Finder _keyed(String key) => find.byKey(ValueKey(key));

Future<void> _tap(WidgetTester tester, String key) async {
  final target = _keyed(key).first;
  await tester.ensureVisible(target);
  await tester.tap(target);
  await tester.pumpAndSettle();
}

Future<void> _tapNoSettle(WidgetTester tester, String key) async {
  final target = _keyed(key).first;
  await tester.ensureVisible(target);
  await tester.tap(target);
  for (var i = 0; i < 4; i++) {
    await tester.pump();
  }
}

void main() {
  testWidgets(
    'A01: first reader_open already uses the 393x852 @3x screen and dpr',
    (tester) async {
      final sdk = _RecordingSdk();
      final state = await _startAndroidApp(tester, sdk);
      expect(find.byType(MobileShell), findsOneWidget);

      await _tap(tester, 'mobile-continue-reading');
      expect(find.byType(MobileReaderPage), findsOneWidget);
      expect(state.activeBook, isNotNull);
      expect(sdk.openCount, 1);

      final style = sdk.firstStyle!;
      // The fallback 620x620@1 style would render tiny text on a 3x phone.
      expect(style['width'], ((_logicalWidth - 26) * _dpr).round());
      expect(
        style['height'],
        ((_logicalHeight - _statusBar - _navigationBar - 92) * _dpr).round(),
      );
      expect(style['font_size_px'], (22 * _dpr).round());
      expect(style['dpi'], (96 * _dpr).round());
      expect(style['margin_horizontal_px'], (40 * _dpr).round());
      expect(style['margin_vertical_px'], (36 * _dpr).round());

      // The measured page area agrees with the estimate, so the first page is
      // never re-laid out a second time.
      expect(
        sdk.calls.where((call) => call == 'reader_restyle'),
        isEmpty,
        reason: 'the estimated viewport must match the measured one',
      );
    },
  );

  testWidgets(
    'A02: reader_page_words is lazy and never delays the first page',
    (tester) async {
      final sdk = _RecordingSdk();
      await _startAndroidApp(tester, sdk);
      await _tapNoSettle(tester, 'mobile-continue-reading');

      // The frame is painted before any word geometry is requested.
      expect(sdk.calls, contains('reader_render_page'));
      expect(
        sdk.calls,
        isNot(contains('reader_page_words')),
        reason: 'words must wait for the page to settle',
      );

      await tester.pump(const Duration(milliseconds: 60));
      expect(sdk.calls, isNot(contains('reader_page_words')));
      await tester.pump(const Duration(milliseconds: 120));
      await tester.pump();
      expect(sdk.calls, contains('reader_page_words'));
    },
  );

  testWidgets('A03: a page turn paints while page words are still in flight', (
    tester,
  ) async {
    final sdk = _RecordingSdk();
    final state = await _startAndroidApp(tester, sdk);
    await _tapNoSettle(tester, 'mobile-continue-reading');

    // Hold the lazy word request open, as a slow 3x device would.
    sdk.wordsGate = Completer<void>();
    await tester.pump(const Duration(milliseconds: 200));
    await tester.pump();
    expect(sdk.calls, contains('reader_page_words'));

    final before = state.position!.page;
    unawaited(state.turnPage(1));
    await tester.pump();
    await tester.pump();

    // The frame advanced although the word geometry is unresolved.
    expect(state.position!.page, before + 1);
    expect(sdk.wordsGate!.isCompleted, isFalse);

    sdk.wordsGate!.complete();
    await tester.pumpAndSettle();
  });

  testWidgets('A04: opening a book preempts queued page work', (tester) async {
    final sdk = _RecordingSdk();
    final state = await _startAndroidApp(tester, sdk);
    await _tap(tester, 'mobile-continue-reading');
    expect(sdk.openCount, 1);

    // The next page render hangs, so the page turn is stuck mid-flight.
    sdk.renderGate = Completer<void>();
    unawaited(state.turnPage(1));
    await tester.pump();
    await tester.pump();
    expect(sdk.openCount, 1);

    // A tap on another book must not wait for that stalled turn.
    final next = state.books.firstWhere(
      (book) => book.hash != state.activeBook?.hash,
    );
    unawaited(state.openBook(next));
    await tester.pump();
    await tester.pump();
    expect(sdk.openCount, 2);

    sdk.renderGate?.complete();
    await tester.pumpAndSettle();
    expect(state.activeBook?.hash, next.hash);
  });

  testWidgets('A05: book taps respond even while the local lane reports busy', (
    tester,
  ) async {
    final sdk = _RecordingSdk();
    final state = await _startAndroidApp(tester, sdk);
    await _tap(tester, 'mobile-nav-library');
    expect(find.byType(MobileLibraryPage), findsOneWidget);

    state.busy = true;
    await tester.pump();
    await _tap(tester, 'mobile-gallery-android-book-1');
    expect(find.byType(MobileReaderPage), findsOneWidget);
    expect(state.activeBook?.hash, 'android-book-1');
  });
}
