import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/mobile/mobile_library_page.dart';
import 'package:moyue_app/mobile/mobile_reader_page.dart';
import 'package:moyue_app/mobile/mobile_sync_page.dart';
import 'package:moyue_app/mobile/mobile_today_page.dart';
import 'package:moyue_app/mobile/mobile_zlibrary_page.dart';
import 'package:moyue_app/state/app_state.dart';

Finder _keyed(String key) => find.byKey(ValueKey(key));

Future<AppState> _start(WidgetTester tester) async {
  debugDefaultTargetPlatformOverride = TargetPlatform.android;
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = const Size(393, 852);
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

Future<void> _pressBack(WidgetTester tester) async {
  await tester.binding.handlePopRoute();
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('system back in the reader closes the book, never the app', (
    tester,
  ) async {
    final platformCalls = <MethodCall>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        platformCalls.add(call);
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );

    final state = await _start(tester);
    await tester.tap(_keyed('mobile-continue-reading'));
    await tester.pumpAndSettle();
    expect(find.byType(MobileReaderPage), findsOneWidget);
    expect(state.section, AppSection.reader);

    await _pressBack(tester);

    expect(find.byType(MobileReaderPage), findsNothing);
    expect(find.byType(MobileTodayPage), findsOneWidget);
    expect(state.activeBook, isNull);
    expect(state.section, AppSection.library);
    expect(find.text('再按一次退出墨阅'), findsNothing);
    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      isEmpty,
    );
  });

  testWidgets('back from a secondary bottom tab returns to Today', (
    tester,
  ) async {
    final state = await _start(tester);

    await tester.tap(_keyed('mobile-nav-library'));
    await tester.pumpAndSettle();
    expect(find.byType(MobileLibraryPage), findsOneWidget);
    expect(state.section, AppSection.library);

    await _pressBack(tester);
    expect(find.byType(MobileTodayPage), findsOneWidget);
    expect(find.byType(MobileLibraryPage), findsNothing);

    await tester.tap(_keyed('mobile-nav-sync'));
    await tester.pumpAndSettle();
    expect(find.byType(MobileSyncPage), findsOneWidget);
    expect(state.section, AppSection.account);

    await _pressBack(tester);
    expect(find.byType(MobileTodayPage), findsOneWidget);
    expect(find.byType(MobileSyncPage), findsNothing);
  });

  testWidgets('home exits only after a second back press within two seconds', (
    tester,
  ) async {
    final platformCalls = <MethodCall>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        platformCalls.add(call);
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );

    await _start(tester);
    expect(find.byType(MobileTodayPage), findsOneWidget);

    await tester.binding.handlePopRoute();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('再按一次退出墨阅'), findsOneWidget);
    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      isEmpty,
    );

    await tester.binding.handlePopRoute();
    await tester.pump();
    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      hasLength(1),
    );
  });

  testWidgets('the double-back window expires after two seconds', (
    tester,
  ) async {
    final platformCalls = <MethodCall>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        platformCalls.add(call);
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );

    await _start(tester);

    await tester.binding.handlePopRoute();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(find.text('再按一次退出墨阅'), findsOneWidget);

    await tester.pump(const Duration(seconds: 3));
    await tester.binding.handlePopRoute();
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));

    expect(
      platformCalls.where((call) => call.method == 'SystemNavigator.pop'),
      isEmpty,
    );
    expect(find.text('再按一次退出墨阅'), findsOneWidget);
  });

  testWidgets(
    'back closes an open typography sheet before leaving the reader',
    (tester) async {
      final state = await _start(tester);
      await tester.tap(_keyed('mobile-continue-reading'));
      await tester.pumpAndSettle();
      expect(find.byType(MobileReaderPage), findsOneWidget);

      await tester.tapAt(const Offset(196, 426));
      await tester.pumpAndSettle();
      await tester.tap(_keyed('mobile-action-typography'));
      await tester.pumpAndSettle();
      expect(_keyed('mobile-typography-sheet'), findsOneWidget);

      await _pressBack(tester);
      expect(_keyed('mobile-typography-sheet'), findsNothing);
      expect(find.byType(MobileReaderPage), findsOneWidget);
      expect(state.activeBook, isNotNull);

      await _pressBack(tester);
      expect(find.byType(MobileReaderPage), findsNothing);
      expect(state.activeBook, isNull);
    },
  );

  testWidgets('back from Z-Library returns to the mobile library', (
    tester,
  ) async {
    await _start(tester);
    await tester.tap(_keyed('mobile-nav-library'));
    await tester.pumpAndSettle();
    await tester.tap(_keyed('mobile-zlibrary-open'));
    await tester.pumpAndSettle();
    expect(find.byType(MobileZLibraryPage), findsOneWidget);

    await _pressBack(tester);

    expect(find.byType(MobileZLibraryPage), findsNothing);
    expect(find.byType(MobileLibraryPage), findsOneWidget);
  });
}
