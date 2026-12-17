import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/desktop/cloud_page.dart';
import 'package:moyue_app/desktop/library_page.dart';
import 'package:moyue_app/state/app_state.dart';

Finder _keyed(String key) => find.byKey(ValueKey(key));

Future<AppState> _start(
  WidgetTester tester, {
  Size size = const Size(1440, 900),
  double dpr = 1,
  TargetPlatform platform = TargetPlatform.macOS,
}) async {
  debugDefaultTargetPlatformOverride = platform;
  tester.view
    ..devicePixelRatio = dpr
    ..physicalSize = size * dpr;
  final state = AppState(MemorySdk());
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

Future<void> _press(WidgetTester tester, String key) async {
  final target = _keyed(key).first;
  await tester.ensureVisible(target);
  await tester.pumpAndSettle();
  await tester.tap(target);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('desktop library leads with the 墨阅云 unified status strip', (
    tester,
  ) async {
    await _start(tester);
    expect(find.byType(LibraryPage), findsOneWidget);
    expect(_keyed('desktop-unified-library-status'), findsOneWidget);
    expect(find.text('墨阅云统一书库'), findsOneWidget);
    expect(_keyed('desktop-unified-count-synced'), findsOneWidget);
    expect(_keyed('desktop-unified-count-cloud'), findsOneWidget);
    expect(_keyed('desktop-unified-count-local'), findsOneWidget);
    expect(_keyed('desktop-unified-sync-all'), findsOneWidget);
    expect(_keyed('unified-library-filters'), findsOneWidget);
    for (final filter in ['all', 'cloud', 'downloaded', 'localOnly']) {
      expect(_keyed('library-filter-$filter'), findsOneWidget);
    }

    // Demo data: every book advertises a cloud copy, so 仅本地 is empty.
    await _press(tester, 'library-filter-localOnly');
    expect(find.text('仅本地筛选下还没有书籍'), findsOneWidget);
    expect(find.text('0 本'), findsOneWidget);
    await _press(tester, 'library-filter-all');
    expect(find.text('7 本'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('desktop cloud page promotes 墨阅云 and groups auxiliary sources', (
    tester,
  ) async {
    await _start(tester);
    await _press(tester, 'nav-cloud');
    expect(find.byType(CloudPage), findsOneWidget);

    final core = _keyed('desktop-cloud-core-card');
    expect(core, findsOneWidget);
    expect(find.text('墨阅云 · 核心书库'), findsOneWidget);
    expect(find.text('扩展书源（辅助）'), findsOneWidget);
    expect(_keyed('cloud-unified-library-status'), findsOneWidget);

    // 墨阅云 is the first service block; auxiliary sources sit below it.
    final coreRect = tester.getRect(core);
    final extendedRect = tester.getRect(find.text('扩展书源（辅助）'));
    expect(coreRect.top, lessThan(extendedRect.top));
    expect(coreRect.left, lessThan(extendedRect.left));

    // The pairing card follows the 墨阅云 sync card in the same first column
    // and stays visible without scrolling.
    final pairRect = tester.getRect(_keyed('desktop-pair-card'));
    expect(pairRect.left, coreRect.left);
    expect(pairRect.top, greaterThan(coreRect.bottom));
    expect(pairRect.bottom, lessThanOrEqualTo(900));
    expect(tester.takeException(), isNull);
  });

  testWidgets('desktop account area routes to the 墨阅云 pairing panel', (
    tester,
  ) async {
    await _start(tester);
    await _press(tester, 'nav-account');
    expect(_keyed('account-pair-kindle'), findsOneWidget);
    await _press(tester, 'account-pair-kindle');
    expect(find.byType(CloudPage), findsOneWidget);
    expect(_keyed('desktop-pair-card'), findsOneWidget);
    expect(_keyed('pair-code-input'), findsOneWidget);
  });

  testWidgets(
    'mobile library shows the unified status strip before the books',
    (tester) async {
      await _start(
        tester,
        size: const Size(393, 852),
        dpr: 3,
        platform: TargetPlatform.android,
      );
      await _press(tester, 'mobile-nav-library');
      expect(_keyed('mobile-unified-library-status'), findsOneWidget);
      expect(find.text('墨阅云统一书库'), findsOneWidget);
      expect(_keyed('mobile-unified-count-synced'), findsOneWidget);
      expect(_keyed('mobile-source-cloud'), findsOneWidget);
      expect(_keyed('mobile-source-downloaded'), findsOneWidget);
      expect(_keyed('mobile-source-localOnly'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
}
