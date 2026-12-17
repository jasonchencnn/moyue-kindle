import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/desktop/account_page.dart';
import 'package:moyue_app/desktop/cloud_page.dart';
import 'package:moyue_app/desktop/library_page.dart';
import 'package:moyue_app/desktop/reader_page.dart';
import 'package:moyue_app/desktop/studio_page.dart';
import 'package:moyue_app/mobile/mobile_shell.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

class _RecordingCloudSdk extends MemorySdk {
  final authRequests = <String>[];

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String operation, [Json request = const {}]) async {
    if (operation == 'auth_login') {
      authRequests.add(operation);
      throw const MoyueSdkException('http', 'HTTP 400', status: 400);
    }
    if (operation == 'auth_register') {
      authRequests.add(operation);
      return {'status': 'confirmation_required'};
    }
    return super.call(operation, request);
  }
}

Future<AppState> startApp(
  WidgetTester tester, {
  Size size = const Size(1440, 900),
  TargetPlatform platform = TargetPlatform.macOS,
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

Future<void> press(WidgetTester tester, String key) async {
  final target = keyed(key).first;
  await tester.ensureVisible(target);
  await tester.tap(target);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('D01: gallery toggle, global search, and opening a book', (
    tester,
  ) async {
    final state = await startApp(tester);
    expect(find.byType(LibraryPage), findsOneWidget);
    // The shelf opens as the staggered gallery by default.
    expect(keyed('staggered-gallery'), findsOneWidget);

    await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyF);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
    await tester.pumpAndSettle();
    expect(keyed('global-search'), findsOneWidget);
    await tester.enterText(keyed('global-search'), '夜航');
    await tester.pumpAndSettle();
    expect(state.query, '夜航');
    expect(find.text('夜航手记'), findsWidgets);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pumpAndSettle();
    expect(state.query, isEmpty);

    await press(tester, 'nav-studio');
    expect(find.byType(StudioPage), findsOneWidget);
    await press(tester, 'theme-editorial');
    expect(state.themeStyle, MoyueThemeStyle.editorial);
    final tokens = Theme.of(
      tester.element(find.byType(StudioPage)),
    ).extension<MoyueThemeTokens>()!;
    expect(tokens.accent, const Color(0xff2563eb));
    expect(state.shelfViewMode, ShelfViewMode.staggeredGallery);
    await tester.tap(
      find.descendant(of: keyed('shelf-mode'), matching: find.text('竖排书脊')),
    );
    await tester.pumpAndSettle();
    await press(tester, 'nav-library');
    expect(keyed('spine-rack'), findsOneWidget);

    await press(tester, 'open-book');
    expect(find.byType(ReaderPage), findsOneWidget);
    expect(state.activeBook, isNotNull);
  });

  testWidgets(
    'D02–D03: keyboard pages, both reader layouts and preserved annotation draft',
    (tester) async {
      final state = await startApp(tester);
      await press(tester, 'open-book');
      expect(keyed('reader-marginalia'), findsOneWidget);
      expect(keyed('progress-caliper'), findsOneWidget);
      final initial = state.position!.page;
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
      await tester.pumpAndSettle();
      expect(state.position!.page, initial + 1);
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pumpAndSettle();
      expect(state.position!.page, initial + 2);

      await tester.tap(
        find.descendant(
          of: keyed('reader-layout-view'),
          matching: find.text('无框双页'),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byTooltip('切换到页码胶囊'));
      await tester.pumpAndSettle();
      expect(keyed('reader-spread'), findsOneWidget);
      expect(keyed('progress-pill'), findsOneWidget);
      expect(state.nextFrame?.position.page, initial + 3);
      final lastPage = state.position!.pageCount - 1;
      await state.goToPage(lastPage);
      await tester.pumpAndSettle();
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
      await tester.pumpAndSettle();
      expect(state.position!.page, lastPage - 2);

      await press(tester, 'assist-toggle');
      expect(keyed('assist-tabs'), findsOneWidget);
      await tester.tap(find.text('笔记').last);
      await tester.pumpAndSettle();
      await tester.enterText(keyed('note-field'), '窗边的一条批注');
      await tester.tap(find.text('AI 翻译').last);
      await tester.pumpAndSettle();
      await tester.enterText(
        keyed('translation-field'),
        'The boundary of light',
      );
      await tester.tap(find.widgetWithText(FilledButton, '翻译'));
      await tester.pumpAndSettle();
      expect(state.translationResult, '光的边界');
      await tester.tap(find.text('笔记').last);
      await tester.pumpAndSettle();
      expect(find.text('窗边的一条批注'), findsOneWidget);
      await press(tester, 'add-note');
      expect(state.notes.single.note, '窗边的一条批注');

      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(state.assistOpen, isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pumpAndSettle();
      expect(find.byType(LibraryPage), findsOneWidget);
    },
  );

  testWidgets('D04–D06: quota, account, and live appearance', (tester) async {
    final state = await startApp(tester);
    await press(tester, 'nav-cloud');
    expect(find.byType(CloudPage), findsOneWidget);
    expect(state.quota?.quota, 104_857_600);
    expect(find.text('30.0 MiB'), findsOneWidget);
    expect(find.text('总容量 100.0 MiB · 剩余 70.0 MiB'), findsOneWidget);
    await press(tester, 'sync-now');
    expect(state.syncStatus, contains('模拟同步完成'));

    await press(tester, 'nav-account');
    expect(find.byType(AccountPage), findsOneWidget);
    expect(find.text('账号与配对'), findsNothing);
    expect(keyed('pair-code'), findsNothing);
    expect(find.text('Kindle 配对'), findsNothing);
    await tester.tap(find.text('注册'));
    await tester.pumpAndSettle();
    expect(find.text('注册账号'), findsOneWidget);
    expect(find.text('已有账号，返回登录'), findsNothing);
    await tester.enterText(keyed('auth-email'), 'reader@example.test');
    await tester.enterText(keyed('auth-password'), 'local-password');
    await press(tester, 'auth-submit');
    expect(state.session?.email, 'reader@example.test');
    expect(find.text('已登录演示账号'), findsOneWidget);
    expect(find.byIcon(Icons.check_circle_outline), findsOneWidget);

    await press(tester, 'nav-studio');
    final initial = state.fontSize;
    await press(tester, 'font-increase');
    expect(state.fontSize, greaterThan(initial));
    await press(tester, 'paper-beige');
    expect(state.paper, ReaderPaper.beige);
    await press(tester, 'theme-editorial');
    await press(tester, 'theme-avant-garde');
    expect(state.themeStyle, MoyueThemeStyle.avantGarde);
    expect(state.paper, ReaderPaper.beige);
    expect(tester.takeException(), isNull);
  });

  testWidgets('account validates credentials and distinguishes API feedback', (
    tester,
  ) async {
    final sdk = _RecordingCloudSdk();
    final state = await startApp(tester, sdk: sdk);
    await press(tester, 'nav-account');

    await press(tester, 'auth-submit');
    expect(find.text('请输入邮箱和密码'), findsOneWidget);
    expect(find.byIcon(Icons.error_outline), findsOneWidget);
    expect(sdk.authRequests, isEmpty);

    await tester.enterText(keyed('auth-email'), 'reader@example.test');
    await tester.enterText(keyed('auth-password'), 'secret123');
    await press(tester, 'auth-submit');
    expect(find.text('登录失败，请检查邮箱和密码'), findsOneWidget);
    expect(find.byIcon(Icons.error_outline), findsOneWidget);

    await tester.tap(find.text('注册'));
    await tester.pumpAndSettle();
    expect(keyed('auth-feedback'), findsNothing);
    await press(tester, 'auth-submit');
    expect(find.text('请查收注册确认邮件'), findsOneWidget);
    expect(find.byIcon(Icons.check_circle_outline), findsOneWidget);
    expect(state.session, isNull);
    expect(sdk.authRequests, ['auth_login', 'auth_register']);
  });

  testWidgets(
    'desktop breakpoint and mobile platform both reach the placeholder',
    (tester) async {
      await startApp(tester, size: const Size(767, 900));
      expect(find.byType(MobileShellPlaceholder), findsOneWidget);
      tester.view.physicalSize = const Size(768, 900);
      await tester.pumpAndSettle();
      expect(find.byType(LibraryPage), findsOneWidget);

      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      await tester.pumpWidget(
        MoyueApp(state: AppState(MemorySdk()), key: const Key('ios')),
      );
      await tester.pumpAndSettle();
      expect(find.byType(MobileShellPlaceholder), findsOneWidget);
    },
  );

  testWidgets('all desktop pages stay usable at 768 px in both themes', (
    tester,
  ) async {
    final state = await startApp(tester, size: const Size(768, 650));
    for (final theme in MoyueThemeStyle.values) {
      state.setThemeStyle(theme);
      await tester.pumpAndSettle();
      await press(tester, 'nav-library');
      await press(tester, 'open-book');
      if (!state.assistOpen) await press(tester, 'assist-toggle');
      expect(keyed('assist-tabs'), findsOneWidget);
      expect(tester.takeException(), isNull);
      for (final page in ['cloud', 'account', 'studio']) {
        await press(tester, 'nav-$page');
        expect(tester.takeException(), isNull);
      }
    }
  });
}
