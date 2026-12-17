import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/desktop/account_page.dart';
import 'package:moyue_app/mobile/mobile_sync_page.dart';
import 'package:moyue_app/state/app_state.dart';

class _RegisterRecordingSdk extends MemorySdk {
  final registerRequests = <Json>[];
  int? nextStatusError;

  @override
  Future<Object?> call(String operation, [Json request = const {}]) async {
    if (operation == 'auth_register') {
      registerRequests.add(Map<String, dynamic>.from(request));
      if (nextStatusError case final status?) {
        nextStatusError = null;
        throw MoyueSdkException(
          'http_error',
          'simulated $status',
          status: status,
        );
      }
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

Future<void> _tapText(WidgetTester tester, String text) async {
  final target = find.text(text).first;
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
  testWidgets(
    'D05: desktop switches to register mode, validates password, echoes errors, and logs in',
    (tester) async {
      final sdk = _RegisterRecordingSdk();
      final state = await _start(
        tester,
        size: const Size(1440, 900),
        dpr: 1,
        platform: TargetPlatform.macOS,
        sdk: sdk,
      );

      await _press(tester, 'nav-account');
      expect(find.byType(AccountPage), findsOneWidget);
      expect(_keyed('auth-confirm-password'), findsNothing);

      // Switch to registration tab.
      await _tapText(tester, '注册');
      expect(_keyed('auth-confirm-password'), findsOneWidget);
      expect(find.text('注册账号'), findsOneWidget);

      // Short password validation blocks SDK call.
      await _enter(tester, 'auth-email', 'reader@example.com');
      await _enter(tester, 'auth-password', '123');
      await _enter(tester, 'auth-confirm-password', '123');
      await _press(tester, 'auth-submit');
      expect(find.text('密码至少需要 6 位字符'), findsOneWidget);
      expect(sdk.registerRequests, isEmpty);

      // Mismatched confirm password validation blocks SDK call.
      await _enter(tester, 'auth-password', 'secret123');
      await _enter(tester, 'auth-confirm-password', 'different');
      await _press(tester, 'auth-submit');
      expect(find.text('两次输入的密码不一致'), findsOneWidget);
      expect(sdk.registerRequests, isEmpty);

      // 409 conflict error from server is echoed clearly.
      sdk.nextStatusError = 409;
      await _enter(tester, 'auth-confirm-password', 'secret123');
      await _press(tester, 'auth-submit');
      expect(sdk.registerRequests, hasLength(1));
      expect(find.text('该邮箱已注册，请直接登录'), findsOneWidget);
      expect(state.session, isNull);

      // Successful registration auto-logs in and shows signed-in state.
      await _press(tester, 'auth-submit');
      expect(sdk.registerRequests, hasLength(2));
      expect(sdk.registerRequests.last['email'], 'reader@example.com');
      expect(sdk.registerRequests.last['password'], 'secret123');
      expect(state.session, isNotNull);
      expect(state.session?.email, 'reader@example.com');
      expect(_keyed('auth-logout'), findsOneWidget);
      expect(find.text('已登录'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'M06: mobile sync page supports registration mode, password confirmation, and auto-login',
    (tester) async {
      final sdk = _RegisterRecordingSdk();
      final state = await _start(
        tester,
        size: const Size(393, 852),
        dpr: 3,
        platform: TargetPlatform.android,
        sdk: sdk,
      );

      await _press(tester, 'mobile-nav-sync');
      expect(find.byType(MobileSyncPage), findsOneWidget);

      await _tapText(tester, '注册');
      expect(_keyed('auth-confirm-password'), findsOneWidget);

      await _enter(tester, 'auth-email', 'mobile@example.com');
      await _enter(tester, 'auth-password', 'pass1234');
      await _enter(tester, 'auth-confirm-password', 'pass9999');
      await _press(tester, 'auth-submit');
      expect(find.text('两次输入的密码不一致'), findsOneWidget);
      expect(sdk.registerRequests, isEmpty);

      await _enter(tester, 'auth-confirm-password', 'pass1234');
      await _press(tester, 'auth-submit');
      expect(sdk.registerRequests, hasLength(1));
      expect(sdk.registerRequests.single['email'], 'mobile@example.com');
      expect(sdk.registerRequests.single['password'], 'pass1234');
      expect(state.session, isNotNull);
      expect(state.session?.email, 'mobile@example.com');
      expect(find.text('ONLINE'), findsOneWidget);
      expect(_keyed('auth-logout'), findsOneWidget);
      expect(tester.takeException(), isNull);
    },
  );
}
