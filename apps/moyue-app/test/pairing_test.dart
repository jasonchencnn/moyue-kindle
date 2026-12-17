import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/mobile/mobile_sync_page.dart';
import 'package:moyue_app/state/app_state.dart';

class _PairRecordingSdk extends MemorySdk {
  final pairRequests = <Json>[];

  @override
  Future<Object?> call(String operation, [Json request = const {}]) async {
    if (operation == 'pair_confirm') {
      pairRequests.add(Map<String, dynamic>.from(request));
    }
    return super.call(operation, request);
  }
}

Future<AppState> _start(
  WidgetTester tester, {
  required Size size,
  required double dpr,
  required TargetPlatform platform,
  required MoyueSdk sdk,
}) async {
  debugDefaultTargetPlatformOverride = platform;
  tester.view
    ..devicePixelRatio = dpr
    ..physicalSize = size * dpr;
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

Finder _keyed(String key) => find.byKey(ValueKey(key));

Future<void> _press(WidgetTester tester, String key) async {
  final target = _keyed(key).first;
  await tester.ensureVisible(target);
  await tester.pumpAndSettle();
  await tester.tap(target);
  await tester.pumpAndSettle();
}

Future<void> _enter(WidgetTester tester, String key, String text) async {
  final field = _keyed(key).first;
  await tester.ensureVisible(field);
  await tester.pumpAndSettle();
  await tester.enterText(field, text);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('D05: desktop pairs a Kindle with the eight-character code', (
    tester,
  ) async {
    final sdk = _PairRecordingSdk();
    final state = await _start(
      tester,
      size: const Size(1440, 900),
      dpr: 1,
      platform: TargetPlatform.macOS,
      sdk: sdk,
    );
    await _press(tester, 'nav-cloud');
    expect(_keyed('desktop-pair-card'), findsOneWidget);
    expect(_keyed('pair-code-input'), findsOneWidget);
    expect(state.demoPairCode, isNotNull);

    await _enter(tester, 'pair-code-input', 'ABC');
    await _press(tester, 'pair-confirm');
    expect(find.text('请输入 8 位 Crockford Base32 配对码'), findsOneWidget);
    expect(sdk.pairRequests, isEmpty);

    final code = state.demoPairCode!;
    await _enter(tester, 'pair-code-input', code);
    await _press(tester, 'pair-confirm');
    expect(state.pairSucceeded, isTrue);
    expect(state.pairMessage, '模拟配对成功');
    expect(find.text('模拟配对成功'), findsOneWidget);
    expect(sdk.pairRequests.single['pair_code'], code);
  });

  testWidgets('M06: mobile sync page exposes the Kindle pairing card', (
    tester,
  ) async {
    final sdk = _PairRecordingSdk();
    final state = await _start(
      tester,
      size: const Size(393, 852),
      dpr: 3,
      platform: TargetPlatform.android,
      sdk: sdk,
    );
    await _press(tester, 'mobile-nav-sync');
    expect(find.byType(MobileSyncPage), findsOneWidget);
    expect(_keyed('mobile-pair-card'), findsOneWidget);
    expect(_keyed('pair-code-input'), findsOneWidget);

    await _enter(tester, 'pair-code-input', 'abcd efgh');
    await _press(tester, 'pair-confirm');
    expect(state.pairMessageIsError, isTrue);

    final code = state.demoPairCode!;
    await _enter(tester, 'pair-code-input', code);
    await _press(tester, 'pair-confirm');
    expect(state.pairSucceeded, isTrue);
    expect(sdk.pairRequests.last['pair_code'], code);
    expect(tester.takeException(), isNull);
  });
}
