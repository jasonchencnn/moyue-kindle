import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/state/app_state.dart';

const _typeface = 'Noto Serif SC';
const _longTypeface = '非常长的自定义字体家族名称 — Custom Simplified Chinese';
const _importedTypeface = '自定义正文';

class _FontSdk extends MemorySdk {
  _FontSdk({this.simulateNative = false});

  final bool simulateNative;
  var fonts = [_typeface, _longTypeface];
  final openedWith = <String>[];
  final restyledWith = <String>[];
  final imports = <String>[];

  @override
  bool get isDemo => !simulateNative;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'reader_list_fonts':
        return fonts;
      case 'reader_import_font':
        imports.add(request['path'] as String);
        return fonts = [...fonts, _importedTypeface];
      case 'reader_open':
        openedWith.add((request['style'] as Json)['font_face'] as String);
      case 'reader_restyle':
        restyledWith.add((request['style'] as Json)['font_face'] as String);
    }
    return super.call(method, request);
  }
}

Finder _key(String key) => find.byKey(ValueKey(key));

Future<AppState> _start(WidgetTester tester, _FontSdk sdk, Size size) async {
  debugDefaultTargetPlatformOverride = size.width < 768
      ? TargetPlatform.android
      : TargetPlatform.macOS;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = size;
  final state = AppState(sdk);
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

Future<void> _choose(WidgetTester tester, String family) async {
  final selector = _key('reader-font-selector');
  await tester.ensureVisible(selector);
  await tester.tap(selector);
  await tester.pumpAndSettle();
  await tester.tap(find.text(family).last);
  await tester.pumpAndSettle();
}

void main() {
  test(
    'font preference reaches the first reader layout after restart',
    () async {
      final directory = await Directory.systemTemp.createTemp(
        'moyue-fonts-test-',
      );
      addTearDown(() => directory.delete(recursive: true));
      final first = AppState(_FontSdk(), dataDirectory: directory);
      await first.initialize();
      await first.setFontFace(_typeface);
      first.dispose();

      final sdk = _FontSdk();
      final second = AppState(sdk, dataDirectory: directory);
      addTearDown(second.dispose);
      await second.initialize();
      expect(second.fontFace, _typeface);
      await second.openBook(second.books.first);
      expect(sdk.openedWith.single, _typeface);
      await second.setFontFace(null);
      expect(sdk.restyledWith.last, isEmpty);
    },
  );

  testWidgets('desktop typography changes the open reader font', (
    tester,
  ) async {
    final sdk = _FontSdk();
    final state = await _start(tester, sdk, const Size(1440, 900));
    await state.openBook(state.books.first);
    await tester.pumpAndSettle();
    await tester.tap(_key('nav-studio'));
    await tester.pumpAndSettle();
    expect(find.text('系统默认'), findsWidgets);
    await _choose(tester, '思源宋体');
    expect(state.fontFace, _typeface);
    expect(sdk.restyledWith.last, _typeface);
    await _choose(tester, '系统默认');
    expect(state.fontFace, isNull);
    expect(sdk.restyledWith.last, isEmpty);
    expect(tester.takeException(), isNull);
  });

  for (final width in [375.0, 390.0, 430.0]) {
    testWidgets(
      'mobile typography font fits and restyles at ${width.toInt()} px',
      (tester) async {
        final sdk = _FontSdk();
        final state = await _start(tester, sdk, Size(width, 852));
        await state.openBook(state.books.first);
        await tester.pumpAndSettle();
        await tester.tapAt(Offset(width / 2, 426));
        await tester.pumpAndSettle();
        await tester.tap(_key('mobile-action-typography'));
        await tester.pumpAndSettle();
        expect(_key('mobile-typography-sheet'), findsOneWidget);
        await _choose(tester, _longTypeface);
        expect(state.fontFace, _longTypeface);
        expect(sdk.restyledWith.last, _longTypeface);
        expect(_key('reader-font-import').hitTestable(), findsOneWidget);
        expect(tester.takeException(), isNull);
      },
    );
  }

  testWidgets('font picker imports to SDK and exposes the new family', (
    tester,
  ) async {
    const channel = MethodChannel('plugins.flutter.io/file_selector');
    final messenger = tester.binding.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(channel, (call) async {
      expect(call.method, 'openFile');
      final groups = (call.arguments as Map)['acceptedTypeGroups'] as List;
      expect((groups.single as Map)['extensions'], ['ttf', 'otf', 'ttc']);
      return ['/picked/custom.ttc'];
    });
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));

    final sdk = _FontSdk(simulateNative: true);
    final state = await _start(tester, sdk, const Size(1440, 900));
    state.navigate(AppSection.studio);
    await tester.pumpAndSettle();
    final import = _key('reader-font-import');
    await tester.ensureVisible(import);
    await tester.tap(import);
    await tester.pumpAndSettle();
    expect(sdk.imports, ['/picked/custom.ttc']);
    await _choose(tester, _importedTypeface);
    expect(state.fontFace, _importedTypeface);
  });
}
