import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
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

const _scannerChannel = MethodChannel('moyue/qr_scanner');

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

void main() {
  group('pairing payloads', () {
    test('extracts the eight-character code from codes and pairing links', () {
      expect(extractPairCode('moyue://pair?code=ABCD-EFGH'), 'ABCDEFGH');
      expect(
        extractPairCode('https://me.chen-cn.top/pair?code=ABCDEFGH'),
        'ABCDEFGH',
      );
      expect(extractPairCode('  abcd efgh  '), 'ABCDEFGH');
      expect(extractPairCode('ABCD-EFGH'), 'ABCDEFGH');
      expect(extractPairCode('moyue://pair?code=abc'), isNull);
      expect(
        extractPairCode('https://me.chen-cn.top/account?code=ABCDEFGH'),
        isNull,
      );
      expect(extractPairCode('hello kindle'), isNull);
      expect(isPairCode('ABCDEFGH'), isTrue);
      expect(isPairCode('ABCDEFG'), isFalse);
    });
  });

  testWidgets('desktop pair card sits above the fold and accepts pasted links', (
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
    final rect = tester.getRect(_keyed('desktop-pair-card'));
    expect(rect.top, greaterThan(0));
    expect(rect.bottom, lessThanOrEqualTo(900));

    final code = state.demoPairCode!;
    await _enter(
      tester,
      'pair-code-input',
      'https://me.chen-cn.top/pair?code=${code.substring(0, 4)}-${code.substring(4)}',
    );
    await _press(tester, 'pair-confirm');
    expect(state.pairSucceeded, isTrue);
    expect(state.pairMessage, '模拟配对成功');
    expect(sdk.pairRequests.single['pair_code'], code);
  });

  testWidgets('desktop account area exposes the pairing shortcut dialog', (
    tester,
  ) async {
    final state = await _start(
      tester,
      size: const Size(1440, 900),
      dpr: 1,
      platform: TargetPlatform.macOS,
      sdk: _PairRecordingSdk(),
    );
    await _press(tester, 'pair-kindle-shortcut');
    expect(_keyed('pair-kindle-dialog'), findsOneWidget);
    expect(_keyed('pair-code-input'), findsOneWidget);
    final code = state.demoPairCode!;
    await _enter(tester, 'pair-code-input', 'moyue://pair?code=$code');
    await _press(tester, 'pair-confirm');
    expect(state.pairSucceeded, isTrue);
    await _press(tester, 'pair-kindle-dialog-close');
    expect(_keyed('pair-kindle-dialog'), findsNothing);
  });

  testWidgets('Android scan button parses the QR payload and pairs at once', (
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
    final calls = <String>[];
    final code = state.demoPairCode!;
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(_scannerChannel, (call) async {
      calls.add(call.method);
      return 'moyue://pair?code=${code.substring(0, 4)}-${code.substring(4)}';
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(_scannerChannel, null),
    );

    await _press(tester, 'mobile-nav-sync');
    expect(_keyed('pair-scan-qr'), findsOneWidget);
    await _press(tester, 'pair-scan-qr');

    expect(calls, ['scan']);
    expect(state.pairSucceeded, isTrue);
    expect(state.pairMessage, '模拟配对成功');
    expect(sdk.pairRequests.single['pair_code'], code);
  });

  testWidgets('Android scanner absence asks for the eight-character code', (
    tester,
  ) async {
    final state = await _start(
      tester,
      size: const Size(393, 852),
      dpr: 3,
      platform: TargetPlatform.android,
      sdk: _PairRecordingSdk(),
    );
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(_scannerChannel, (call) async {
      throw PlatformException(code: 'SCANNER_UNAVAILABLE', message: '没有可用扫码器');
    });
    addTearDown(
      () => messenger.setMockMethodCallHandler(_scannerChannel, null),
    );

    await _press(tester, 'mobile-nav-sync');
    await _press(tester, 'pair-scan-qr');
    expect(state.pairMessageIsError, isTrue);
    expect(find.text('当前系统没有可用的扫码器，请手动输入 Kindle 上的 8 位配对码'), findsOneWidget);
  });
}
