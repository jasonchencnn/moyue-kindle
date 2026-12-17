import 'dart:convert';
import 'dart:ui' show PointerDeviceKind;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/demo_books.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/widgets/reader_word_canvas.dart';
import 'package:moyue_app/core/reader_tools.dart';
import 'package:moyue_app/core/window_stealth.dart';
import 'package:moyue_app/desktop/reader_assist.dart';
import 'package:moyue_app/desktop/reader_sidebar.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

Finder _key(String key) => find.byKey(ValueKey(key));

Future<AppState> _reader(
  WidgetTester tester, {
  double width = 1360,
  bool mobile = false,
  DateTime Function()? clock,
  MemorySdk? sdk,
}) async {
  debugDefaultTargetPlatformOverride = mobile
      ? TargetPlatform.iOS
      : TargetPlatform.macOS;
  tester.view
    ..physicalSize = Size(width, 820)
    ..devicePixelRatio = 1;
  final state = AppState(sdk ?? MemorySdk(), clock: clock);
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio();
    debugDefaultTargetPlatformOverride = null;
  });
  await tester.pumpWidget(MoyueApp(state: state));
  await tester.pumpAndSettle();
  await state.openBook(state.books.first);
  await tester.pumpAndSettle();
  return state;
}

Future<void> _tap(WidgetTester tester, String key) async {
  await tester.tap(_key(key));
  await tester.pumpAndSettle();
}

Future<void> _shortcut(
  WidgetTester tester,
  LogicalKeyboardKey key, {
  bool shift = false,
}) async {
  await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
  if (shift) await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
  await tester.sendKeyEvent(key);
  if (shift) await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
  await tester.pumpAndSettle();
}

class _BitmapSearchSdk extends MemorySdk {
  static Json _word(
    int page,
    String text,
    int start,
    int end,
    int x, {
    String path = 'p[1]/text()',
  }) => {
    'text': text,
    'start_xpointer': '/body/DocFragment[${page + 1}]/$path.$start',
    'end_xpointer': '/body/DocFragment[${page + 1}]/$path.$end',
    'rects': [
      {'x': x, 'y': 32, 'width': 22, 'height': 16},
    ],
  };

  static List<Json> _words(int page) => [
    _word(page, '晨', 0, 1, 24, path: 'p[1]/text()[1]'),
    _word(page, '光', 0, 1, 55, path: 'p[1]/em/span[2]/text()'),
    _word(page, '墨', 0, 1, 86, path: 'p[2]/text()'),
    _word(page, '阅', 1, 2, 124, path: 'p[2]/text()'),
  ];

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'reader_render_page':
        final frame = await super.call(method, request) as Json;
        return {
          ...frame,
          'text': null,
          'pixels': Uint8List(160 * 100 * 4),
          'width': 160,
          'height': 100,
          'stride': 640,
        };
      case 'reader_page_words':
        return _words(request['page'] as int);
      case 'reader_goto_xpointer':
        final anchor = request['xpointer'] as String;
        final fragment = RegExp(
          r'^/body/DocFragment\[(\d+)\]/',
        ).firstMatch(anchor);
        if (fragment != null) {
          final page = int.parse(fragment[1]!) - 1;
          return super.call(method, {...request, 'xpointer': 'page:$page'});
        }
        return super.call(method, request);
      case 'reader_search_text':
        if (request['query'] != '晨光') return [];
        final words = _words(5);
        return [
          {
            'page': 5,
            'xpointer': words[0]['start_xpointer'],
            'end_xpointer': words[1]['end_xpointer'],
            'snippet': '晨光',
            'rects': [
              ...words[0]['rects'] as List,
              ...words[1]['rects'] as List,
            ],
          },
        ];
      default:
        return super.call(method, request);
    }
  }
}

ReaderWordPainter _wordPainter(WidgetTester tester, Finder finder) =>
    tester.widget<CustomPaint>(finder).painter! as ReaderWordPainter;

void main() {
  testWidgets(
    'native bitmap search highlights both inline nodes and saves a continuous quote',
    (tester) async {
      final state = await _reader(tester, sdk: _BitmapSearchSdk());
      await _tap(tester, 'reader-sidebar-tab-3');
      await tester.enterText(_key('reader-search-field'), '晨光');
      await tester.pump(const Duration(milliseconds: 220));
      await tester.pumpAndSettle();
      expect(state.position!.page, 3);
      await tester.tap(find.text('第 6 页'));
      await tester.pumpAndSettle();
      expect(state.position!.page, 5);
      final overlay = _key('reader-word-overlay');
      var painter = _wordPainter(tester, overlay);
      expect(painter.marks.map((mark) => mark.rect), [
        painter.words[0].single,
        painter.words[1].single,
      ]);
      expect(painter.marks.every((mark) => mark.search), isTrue);
      await tester.pump(const Duration(seconds: 5));
      expect(_wordPainter(tester, overlay).marks, isEmpty);

      painter = _wordPainter(tester, overlay);
      final topLeft = tester.getTopLeft(overlay);
      final start = topLeft + painter.words[0].single.center;
      final end = topLeft + painter.words[1].single.center;
      await tester.dragFrom(start, end - start, kind: PointerDeviceKind.mouse);
      await tester.pumpAndSettle();
      await _tap(tester, 'highlight-mint');
      final note = state.notes.single;
      expect(note.xpointer0, '/body/DocFragment[6]/p[1]/text()[1].0');
      expect(note.xpointer1, '/body/DocFragment[6]/p[1]/em/span[2]/text().1');
      expect(note.text, '晨光');
      expect(note.color, 'green');
      expect(_wordPainter(tester, overlay).marks.length, 2);
      await state.turnPage(1);
      await tester.pumpAndSettle();
      expect(_wordPainter(tester, overlay).marks, isEmpty);
      final book = state.activeBook!;
      await state.closeBook();
      await state.openBook(book);
      await state.goToPage(5);
      await tester.pumpAndSettle();
      expect(_wordPainter(tester, overlay).marks.length, 2);
    },
  );

  testWidgets('mobile bitmap margins turn pages and words open five colors', (
    tester,
  ) async {
    final state = await _reader(
      tester,
      mobile: true,
      width: 390,
      sdk: _BitmapSearchSdk(),
    );
    final overlay = _key('reader-word-overlay');
    expect(state.frame!.words, hasLength(4));
    final page = state.position!.page;
    final canvas = tester.getRect(_key('mobile-reader-canvas'));
    final word =
        tester.getTopLeft(overlay) +
        _wordPainter(tester, overlay).words.first.single.center;
    final right = Offset(canvas.left + canvas.width * .8, word.dy);
    final left = Offset(canvas.left + canvas.width * .2, word.dy);
    for (final (point, expectedPage) in [(right, page + 1), (left, page)]) {
      await tester.tapAt(point);
      await tester.pumpAndSettle();
      expect(state.position!.page, expectedPage);
      expect(_key('reader-word-toolbar'), findsNothing);
    }

    await tester.tapAt(Offset(canvas.center.dx, word.dy - 75));
    await tester.pumpAndSettle();
    expect(_key('mobile-reader-topbar'), findsOneWidget);
    expect(state.position!.page, page);

    final lastWord =
        tester.getTopLeft(overlay) +
        _wordPainter(tester, overlay).words.last.single.center;
    final selection = await tester.startGesture(word);
    await tester.pump(const Duration(milliseconds: 600));
    await selection.moveTo(lastWord);
    await selection.up();
    await tester.pumpAndSettle();
    expect(_key('reader-word-toolbar'), findsOneWidget);
    for (final color in ReaderHighlight.values) {
      expect(_key('highlight-${color.name}').hitTestable(), findsOneWidget);
    }
    await _tap(tester, 'highlight-mint');
    expect(state.notes.single.text, '晨光\n墨\n阅');
    await tester.tapAt(word);
    await tester.pumpAndSettle();
    expect(_key('reader-word-toolbar'), findsOneWidget);
    expect(state.position!.page, page);
  });

  testWidgets(
    'parallel read keeps positions independent and links left turns',
    (tester) async {
      final state = await _reader(tester);
      final secondary = state.books.firstWhere(
        (book) => book.hash != state.activeBook!.hash,
      );
      await _shortcut(tester, LogicalKeyboardKey.keyK);
      await tester.enterText(_key('reader-command-query'), 'parallel');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      await _tap(tester, 'parallel-book-${secondary.hash}');
      expect(state.secondaryReader!.book.hash, secondary.hash);

      final left = state.position!.page;
      final right = state.secondaryReader!.position.page;
      await _tap(tester, 'parallel-secondary-next');
      expect(state.position!.page, left);
      expect(state.secondaryReader!.position.page, right + 1);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
      await tester.pumpAndSettle();
      expect(state.position!.page, left + 1);
      expect(state.secondaryReader!.position.page, right + 1);

      final width = tester.getSize(_key('parallel-primary-pane')).width;
      await tester.drag(_key('parallel-divider'), const Offset(600, 0));
      await tester.pumpAndSettle();
      expect(state.parallelRatio, .75);
      expect(
        tester.getSize(_key('parallel-primary-pane')).width,
        greaterThan(width),
      );
      await tester.drag(_key('parallel-divider'), const Offset(-900, 0));
      await tester.pumpAndSettle();
      expect(state.parallelRatio, .25);
      await _tap(tester, 'parallel-link-toggle');
      await state.turnPage(1);
      await tester.pumpAndSettle();
      expect(state.position!.page, left + 2);
      expect(state.secondaryReader!.position.page, right + 2);
      await _tap(tester, 'parallel-read-toggle');
      expect(state.secondaryReader, isNull);
      expect(state.position!.page, left + 2);
      await state.openSecondary(secondary);
      await tester.pumpAndSettle();
      expect(state.secondaryReader!.position.page, right + 2);
      state.setAssistOpen(true);
      tester.view.physicalSize = const Size(768, 820);
      state.setParallelRatio(.75);
      await tester.pumpAndSettle();
      expect(_key('parallel-secondary-progress'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('mobile drawer opens a full-text hit and offers note filters', (
    tester,
  ) async {
    final state = await _reader(tester, mobile: true, width: 390);
    await tester.tapAt(tester.getCenter(_key('mobile-reader-canvas')));
    await tester.pumpAndSettle();
    await _tap(tester, 'mobile-reader-toc-btn');
    await tester.tap(find.text('搜索'));
    await tester.pumpAndSettle();
    await tester.enterText(_key('reader-search-field'), '清晨的风');
    await tester.pump(const Duration(milliseconds: 220));
    await tester.pumpAndSettle();
    await tester.tap(find.text('第 1 页'));
    await tester.pumpAndSettle();
    expect(state.position!.page, 0);
    final overlay = _key('reader-word-overlay').first;
    expect(
      _wordPainter(tester, overlay).marks.where((mark) => mark.search),
      isNotEmpty,
    );

    final painter = _wordPainter(tester, overlay);
    await tester.tapAt(
      tester.getTopLeft(overlay) + painter.words[0].single.center,
    );
    await tester.pumpAndSettle();
    await _tap(tester, 'highlight-yellow');
    expect(state.notes.single.text, '清');
    await tester.tapAt(
      tester.getTopLeft(overlay) + painter.words[0].single.center,
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('写笔记'));
    await tester.pumpAndSettle();
    await tester.enterText(_key('word-note-field'), '精确批注');
    await _tap(tester, 'word-note-save');
    expect(state.notes.single.note, '精确批注');
    expect(state.notes.single.color, 'yellow');
    await tester.pump(const Duration(seconds: 5));
    expect(_wordPainter(tester, overlay).marks.single.search, isFalse);
  });

  testWidgets('Notebook filters colors and copies ordered Markdown and JSON', (
    tester,
  ) async {
    final state = await _reader(tester);
    await state.goToPage(6);
    final later = state.frame!;
    await state.saveWordSelection(
      later,
      later.words.first,
      later.words.first,
      '晚',
      color: ReaderHighlight.pink,
      comment: '后写',
    );
    await state.goToPage(0);
    final first = state.frame!;
    await state.saveWordSelection(
      first,
      first.words.first,
      first.words.first,
      '清',
      color: ReaderHighlight.mint,
      comment: '先写',
    );
    await state.toggleBookmark();
    state.setAssistTab(1);
    state.setAssistOpen(true);
    await tester.pumpAndSettle();
    final clipboard = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          clipboard.add((call.arguments as Map)['text'] as String);
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );

    await tester.enterText(_key('book-note-field'), '全书阅读手记');
    await _tap(tester, 'book-note-save');
    await tester.ensureVisible(_key('notebook-filter-green'));
    await _tap(tester, 'notebook-filter-green');
    expect(find.text('先写'), findsOneWidget);
    expect(find.text('后写'), findsNothing);
    await tester.ensureVisible(_key('notebook-export'));
    await _tap(tester, 'notebook-export');
    await tester.tap(find.text('复制 JSON'));
    await tester.pumpAndSettle();
    final data = jsonDecode(clipboard.single) as Json;
    expect(data['book_note'], '全书阅读手记');
    expect(data['title'], state.activeBook!.title);
    expect(data['author'], state.activeBook!.author);
    expect(DateTime.tryParse(data['exported_at'] as String), isNotNull);
    final annotations = (data['annotations'] as List).cast<Json>();
    expect(annotations.map((item) => item['page']), [1, 1, 7]);
    expect(annotations.map((item) => item['kind']), contains('bookmark'));
    expect(annotations.last['color'], 'red');
    expect(annotations.last['chapter'], isNotNull);
    await _tap(tester, 'notebook-export');
    await tester.tap(find.text('复制 Markdown'));
    await tester.pumpAndSettle();
    final markdown = clipboard.last;
    expect(markdown, contains('全书阅读手记'));
    expect(markdown, contains('> 清'));
    expect(markdown.indexOf('先写'), lessThan(markdown.indexOf('后写')));
  });

  testWidgets(
    'desktop chrome retains sidebar, pin and navigation across books and resize',
    (tester) async {
      final state = await _reader(tester);
      expect(find.byType(ReaderSidebar), findsOneWidget);
      final before = tester.getSize(_key('desktop-reader-paper')).width;
      await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderSidebar), findsNothing);
      expect(
        tester.getSize(_key('desktop-reader-paper')).width,
        greaterThan(before),
      );
      await tester.sendKeyEvent(LogicalKeyboardKey.bracketLeft);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderSidebar), findsOneWidget);
      await _tap(tester, 'reader-sidebar-toggle');
      await _tap(tester, 'reader-nav-toggle');
      await tester.sendKeyEvent(LogicalKeyboardKey.keyN);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderAssist), findsOneWidget);
      final pinned = tester.getSize(_key('desktop-reader-paper')).width;
      await _tap(tester, 'reader-assist-pin');
      expect(state.assistPinned, isFalse);
      expect(
        tester.getSize(_key('desktop-reader-paper')).width,
        greaterThan(pinned),
      );
      expect(_key('nav-reader'), findsNothing);
      await state.openBook(state.books[1]);
      tester.view.physicalSize = const Size(790, 820);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderSidebar), findsNothing);
      expect(find.byType(ReaderAssist), findsOneWidget);
      expect(state.assistPinned, isFalse);
      expect(_key('nav-reader'), findsNothing);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyN);
      await tester.pumpAndSettle();
      expect(find.byType(ReaderAssist), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'stealth pill toggles adjustments, native drag geometry, and size presets',
    (tester) async {
      const channel = MethodChannel('moyue/window_stealth');
      final messenger = tester.binding.defaultBinaryMessenger;
      final calls = <MethodCall>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return null;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final state = await _reader(tester);
      state.setAssistOpen(true);
      await tester.pumpAndSettle();
      await _shortcut(tester, LogicalKeyboardKey.keyM, shift: true);
      expect(calls.single.method, 'setStealthMode');
      expect(calls.single.arguments, {
        'enabled': true,
        'adjusting': false,
        'alwaysOnTop': false,
      });
      expect(
        tester.widget<ColoredBox>(_key('desktop-reader-paper')).color,
        Colors.transparent,
      );
      expect(
        tester.widget<Scaffold>(find.byType(Scaffold)).backgroundColor,
        Colors.transparent,
      );
      expect(find.byType(ReaderSidebar), findsNothing);
      expect(find.byType(ReaderAssist), findsNothing);
      expect(_key('nav-reader'), findsNothing);
      expect(_key('stealth-pill').hitTestable(), findsOneWidget);
      expect(_key('stealth-adjustment-border'), findsNothing);
      expect(_key('stealth-drag-bar'), findsNothing);
      await _tap(tester, 'stealth-pill');
      expect(_key('stealth-adjustment-border'), findsOneWidget);
      final surface = tester.getRect(_key('stealth-surface'));
      final dragBar = tester.getRect(_key('stealth-drag-bar'));
      expect(calls.last.method, 'setStealthMode');
      expect(calls.last.arguments, {
        'enabled': true,
        'adjusting': true,
        'alwaysOnTop': false,
        'dragBar': {
          'left': dragBar.left - surface.left,
          'top': dragBar.top - surface.top,
          'right': surface.right - dragBar.right,
          'height': dragBar.height,
        },
      });
      for (final preset in ['small', 'medium', 'wide']) {
        await _tap(tester, 'stealth-size-$preset');
        expect(calls.last.method, 'resize');
        expect(calls.last.arguments, preset);
      }
      await _tap(tester, 'stealth-topmost');
      await tester.tapAt(tester.getCenter(_key('stealth-opacity')));
      await tester.pumpAndSettle();
      expect(state.stealthOpacity, closeTo(.60, .04));
      await state.setStealthOptions(opacity: .01);
      await tester.pumpAndSettle();
      expect(
        tester.widget<Opacity>(_key('stealth-reading-opacity')).opacity,
        .20,
      );
      expect(_key('stealth-pill').hitTestable(), findsOneWidget);
      await _tap(tester, 'stealth-pill');
      expect(_key('stealth-adjustment-border'), findsNothing);
      expect(_key('stealth-drag-bar'), findsNothing);
      expect(_key('stealth-adjustment-panel'), findsNothing);
      expect(calls.last.arguments, {
        'enabled': true,
        'adjusting': false,
        'alwaysOnTop': true,
      });
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(calls.last.method, 'bossHide');
      expect(_key('boss-restore'), findsOneWidget);
      await _tap(tester, 'boss-restore');
      expect(calls.last.method, 'bossRestore');
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      await messenger.handlePlatformMessage(
        channel.name,
        const StandardMethodCodec().encodeMethodCall(
          const MethodCall('bossRestored'),
        ),
        (_) {},
      );
      await tester.pumpAndSettle();
      expect(state.bossHidden, isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyM);
      await tester.pumpAndSettle();
      expect(calls.last.method, 'setStealthMode');
      expect((calls.last.arguments as Map)['enabled'], isFalse);
      expect(find.byType(ReaderSidebar), findsOneWidget);
      expect(find.byType(ReaderAssist), findsOneWidget);
      expect(_key('nav-reader'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'stealth reading adapts to light, eye-comfort, dark, and OLED paper',
    (tester) async {
      const channel = MethodChannel('moyue/window_stealth');
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (_) async => null);
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final state = await _reader(tester);
      await state.setStealthEnabled(true);
      await tester.pumpAndSettle();
      Color? currentInk() => tester
          .widget<SelectableText>(
            find.descendant(
              of: _key('reader-marginalia'),
              matching: find.byType(SelectableText),
            ),
          )
          .style
          ?.color;
      for (final (paper, color) in [
        (ReaderPaper.plaster, const Color(0xff111113)),
        (ReaderPaper.beige, const Color(0xffffefda)),
        (ReaderPaper.bamboo, const Color(0xffffefda)),
        (ReaderPaper.obsidian, const Color(0xfff0f1f3)),
        (ReaderPaper.oled, const Color(0xfff0f1f3)),
      ]) {
        state.setPaper(paper);
        await tester.pumpAndSettle();
        expect(currentInk(), color);
      }
      await _tap(tester, 'stealth-pill');
      await _tap(tester, 'stealth-ink-deep');
      expect(currentInk(), const Color(0xff111113));
      await _tap(tester, 'stealth-backdrop');
      ColoredBox backdrop() =>
          tester.widget<ColoredBox>(_key('stealth-reading-backdrop'));
      expect(backdrop().color.computeLuminance(), greaterThan(.5));
      await _tap(tester, 'stealth-ink-warm');
      expect(currentInk(), const Color(0xffffefda));
      expect(backdrop().color.computeLuminance(), lessThan(.1));
      await _tap(tester, 'stealth-ink-pale');
      expect(currentInk(), const Color(0xfff0f1f3));
      state.setPaper(ReaderPaper.plaster);
      await tester.pumpAndSettle();
      expect(currentInk(), const Color(0xfff0f1f3));
      await _tap(tester, 'stealth-ink-automatic');
      expect(currentInk(), const Color(0xff111113));
      await _tap(tester, 'stealth-backdrop');
      expect(_key('stealth-reading-backdrop'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'stealth adjustments fit the smallest window and update a bitmap page',
    (tester) async {
      const channel = MethodChannel('moyue/window_stealth');
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (_) async => null);
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final state = await _reader(tester, sdk: _BitmapSearchSdk());
      await state.setStealthEnabled(true);
      await tester.pumpAndSettle();
      tester.view.physicalSize = const Size(360, 260);
      await tester.pumpAndSettle();
      await _tap(tester, 'stealth-pill');
      ColorFilter currentFilter() =>
          tester.widget<ReaderBitmapPage>(find.byType(ReaderBitmapPage)).filter;
      final deep = currentFilter();
      state.setPaper(ReaderPaper.oled);
      await tester.pumpAndSettle();
      final pale = currentFilter();
      expect(pale, isNot(deep));
      await _tap(tester, 'stealth-ink-deep');
      expect(currentFilter(), deep);
      expect(_key('stealth-pill').hitTestable(), findsOneWidget);
      await _tap(tester, 'stealth-pill');
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('window bridge gracefully accepts a missing runner', (
    tester,
  ) async {
    const bridge = WindowStealth();
    final messenger = tester.binding.defaultBinaryMessenger;
    const channel = MethodChannel('moyue/window_stealth');
    messenger.setMockMessageHandler(channel.name, (_) async => null);
    addTearDown(() => messenger.setMockMessageHandler(channel.name, null));
    expect(
      await bridge.setStealthMode(
        enabled: true,
        adjusting: false,
        alwaysOnTop: false,
      ),
      isFalse,
    );
    expect(await bridge.resize(StealthWindowSize.small), isFalse);
    expect(await bridge.bossHide(), isFalse);
    expect(await bridge.bossRestore(), isFalse);
  });

  testWidgets(
    'desktop ruler tracks pointer and command search opens the sidebar search',
    (tester) async {
      final state = await _reader(tester);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyR);
      await tester.pumpAndSettle();
      expect(_key('reading-ruler'), findsOneWidget);
      final paper = tester.getRect(_key('desktop-reader-paper'));
      final mouse = await tester.createGesture(kind: PointerDeviceKind.mouse);
      await mouse.addPointer(location: paper.center);
      await mouse.moveTo(
        Offset(paper.center.dx, paper.top + paper.height * .70),
      );
      await tester.pumpAndSettle();
      expect(state.desktopRulerPosition, closeTo(.70, .02));
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      await tester.pumpAndSettle();
      expect(state.rulerFollowsPointer, isFalse);
      expect(state.desktopRulerPosition, lessThan(.70));
      await mouse.removePointer();

      await _shortcut(tester, LogicalKeyboardKey.keyP, shift: true);
      await tester.enterText(_key('reader-command-query'), 'ruler focus');
      await tester.pumpAndSettle();
      expect(find.text('切换阅读标尺'), findsOneWidget);
      expect(find.text('切换主题'), findsNothing);
      await tester.tap(find.text('切换阅读标尺'));
      await tester.pumpAndSettle();
      expect(_key('reading-ruler'), findsNothing);
      await _shortcut(tester, LogicalKeyboardKey.keyK);
      await tester.enterText(_key('reader-command-query'), '搜索');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(state.readerSidebarTab, 3);
      final query = demoPassages.first.substring(0, 3);
      final page = state.position!.page;
      await tester.enterText(_key('reader-search-field'), query);
      await tester.pump(const Duration(milliseconds: 220));
      await tester.pumpAndSettle();
      expect(find.text('第 1 页'), findsOneWidget);
      expect(state.position!.page, page);
      await tester.tap(find.text('第 1 页'));
      await tester.pumpAndSettle();
      expect(state.position!.page, 0);
    },
  );

  testWidgets(
    'desktop bookmark, color changes and elapsed pace use the active book',
    (tester) async {
      var now = DateTime(2026, 12, 9, 21);
      final state = await _reader(tester, clock: () => now);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyB);
      await tester.pumpAndSettle();
      expect(state.currentBookmark?.kind, 'bookmark');
      await _tap(tester, 'reader-bookmark');
      expect(state.currentBookmark, isNull);
      for (final color in ReaderHighlight.values) {
        await _tap(tester, 'desktop-highlight-menu');
        expect(find.text(color.label), findsOneWidget);
        await tester.tap(find.text(color.label));
        await tester.pumpAndSettle();
        expect(state.notes.single.color, color.code);
      }
      final original = state.activeBook!;
      final initial = state.readingTime;
      now = now.add(const Duration(seconds: 12));
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
      await tester.pumpAndSettle();
      expect(state.readingTime, isNot(initial));
      final detail = tester.widget<Text>(_key('reader-progress-detail')).data!;
      expect(detail, contains('全书'));
      expect(detail, contains(state.readingTime));
      await state.closeBook();
      await state.openBook(original);
      await tester.pumpAndSettle();
      expect(state.notes.single.color, ReaderHighlight.lilac.code);
    },
  );

  testWidgets('mobile thirds, swipe, toolbars, OLED and dimming', (
    tester,
  ) async {
    final state = await _reader(tester, mobile: true, width: 375);
    final body = tester.getRect(_key('mobile-reader-canvas'));
    final y = body.center.dy;
    final before = state.position!.page;
    await tester.tapAt(Offset(body.left + body.width * .70, y));
    await tester.pumpAndSettle();
    expect(state.position!.page, before + 1);
    await tester.tapAt(Offset(body.left + body.width * .30, y));
    await tester.pumpAndSettle();
    expect(state.position!.page, before);
    await tester.flingFrom(
      Offset(body.right - 60, y),
      const Offset(-160, 0),
      800,
    );
    await tester.pumpAndSettle();
    expect(state.position!.page, before + 1);
    await tester.tapAt(Offset(body.center.dx, y));
    await tester.pumpAndSettle();
    expect(_key('mobile-reader-topbar'), findsOneWidget);
    expect(_key('mobile-reader-bottombar'), findsOneWidget);
    for (final action in ['toc', 'light', 'progress', 'typography', 'auto']) {
      expect(_key('mobile-action-$action').hitTestable(), findsOneWidget);
    }
    await _tap(tester, 'mobile-action-light');
    await _tap(tester, 'reader-light-oled');
    expect(state.paper, ReaderPaper.oled);
    expect(
      tester.widget<ColoredBox>(_key('mobile-reader-page')).color,
      Colors.black,
    );
    await tester.tapAt(tester.getCenter(_key('reader-brightness')));
    await tester.pumpAndSettle();
    final mask = tester.widget<ColoredBox>(_key('reader-brightness-mask'));
    expect(mask.color.a, closeTo(1 - state.readerBrightness, .001));
    await tester.tap(find.byTooltip('关闭面板'));
    await tester.pumpAndSettle();
    await _tap(tester, 'mobile-action-progress');
    expect(find.textContaining('预计剩余'), findsOneWidget);
    await tester.tap(find.byTooltip('关闭面板'));
    await tester.pumpAndSettle();
    await tester.tapAt(Offset(body.center.dx, y));
    await tester.pumpAndSettle();
    expect(_key('mobile-reader-topbar'), findsNothing);
    expect(_key('mobile-reader-bottombar'), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets(
    'mobile auto-turn respects interval, pause, resume, and last page',
    (tester) async {
      final state = await _reader(tester, mobile: true, width: 390);
      await _tap(tester, 'mobile-reader-canvas');
      await _tap(tester, 'mobile-action-auto');
      final slider = tester.getRect(_key('reader-auto-interval'));
      await tester.tapAt(Offset(slider.left + 20, slider.center.dy));
      await tester.pumpAndSettle();
      expect(tester.widget<Slider>(_key('reader-auto-interval')).value, 3);
      await _tap(tester, 'mobile-ruler-switch');
      await _tap(tester, 'reader-auto-switch');
      await tester.tap(find.byTooltip('关闭面板'));
      await tester.pumpAndSettle();
      expect(_key('reading-ruler'), findsOneWidget);
      final start = state.position!.page;
      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
      expect(state.position!.page, start + 1);
      await _tap(tester, 'reader-auto-pause');
      await tester.pump(const Duration(seconds: 12));
      expect(state.position!.page, start + 1);
      await state.goToPage(state.position!.pageCount - 2);
      await tester.pumpAndSettle();
      await _tap(tester, 'reader-auto-pause');
      await tester.pump(const Duration(seconds: 3));
      await tester.pumpAndSettle();
      expect(state.position!.page, state.position!.pageCount - 1);
      expect(find.byTooltip('继续自动翻页'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  for (final width in [375.0, 390.0, 430.0]) {
    testWidgets('mobile five colors and bookmarks fit at ${width.toInt()} px', (
      tester,
    ) async {
      final state = await _reader(tester, mobile: true, width: width);
      await _tap(tester, 'mobile-reader-canvas');
      await _tap(tester, 'reader-bookmark');
      expect(state.currentBookmark?.kind, 'bookmark');
      await _tap(tester, 'mobile-action-toc');
      await tester.tap(find.text('书签').last);
      await tester.pumpAndSettle();
      expect(find.text('书签 1'), findsOneWidget);
      await tester.tap(find.text('书签 1'));
      await tester.pumpAndSettle();
      await _tap(tester, 'mobile-action-notes');
      for (final color in ReaderHighlight.values) {
        await _tap(tester, 'mobile-highlight-palette');
        expect(_key('highlight-${color.name}').hitTestable(), findsOneWidget);
        await _tap(tester, 'highlight-${color.name}');
        expect(
          state.notes.singleWhere((note) => note.style == 'highlight').color,
          color.code,
        );
        expect(tester.takeException(), isNull);
      }
      await _tap(tester, 'mobile-tool-close');
      await _tap(tester, 'mobile-reader-canvas');
      await _tap(tester, 'reader-bookmark');
      expect(state.currentBookmark, isNull);
      expect(tester.takeException(), isNull);
    });
  }
}
