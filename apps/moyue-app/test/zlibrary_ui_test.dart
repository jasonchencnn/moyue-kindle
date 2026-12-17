import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/zlibrary.dart';
import 'package:moyue_app/mobile/mobile_zlibrary_page.dart';
import 'package:moyue_app/state/app_state.dart';

class _FakeTransport implements ZLibraryTransport {
  final routes = <String, ZLibraryResponse Function(ZLibraryRequest)>{};

  @override
  Future<ZLibraryResponse> send(ZLibraryRequest request) async {
    final handler = routes['${request.method} ${request.uri.path}'];
    if (handler == null) throw const SocketException('offline');
    return handler(request);
  }

  @override
  Future<void> download(
    ZLibraryRequest request,
    File target, {
    void Function(int received, int? total)? onProgress,
  }) async {}

  @override
  void close() {}
}

ZLibraryResponse _json(int status, Object body) => ZLibraryResponse(
  status: status,
  body: Uint8List.fromList(utf8.encode(jsonEncode(body))),
);

_FakeTransport _transport() {
  final transport = _FakeTransport();
  transport.routes['GET /api/zlibrary/entries'] = (_) => _json(200, {
    'updated_at': '2026-12-10T08:00:00.000Z',
    'ttl_seconds': 300,
    'source': 'config',
    'entries': [
      {
        'id': 'a',
        'name': 'Mirror A',
        'url': 'https://a.test',
        'status': 'online',
        'latency_ms': 12,
      },
    ],
  });
  transport.routes['POST /eapi/user/login'] = (_) => _json(200, {
    'success': 1,
    'user': {'id': 7, 'email': 'reader@test.dev'},
  });
  transport.routes['GET /eapi/book/search'] = (_) => _json(200, {
    'success': 1,
    'books': [
      {
        'id': 42,
        'hash': 'deadbeef',
        'title': '光的边界',
        'author': '林照',
        'extension': 'txt',
        'filesize': 2048,
      },
    ],
  });
  return transport;
}

AppState _state(_FakeTransport transport) => AppState(
  MemorySdk(),
  zlibraryClient: ZLibraryClient(
    transport: transport,
    cloudApiBase: Uri.parse('https://cloud.test/api'),
  ),
);

Future<AppState> _start(
  WidgetTester tester,
  AppState state, {
  required Size size,
  required double dpr,
  required TargetPlatform platform,
}) async {
  debugDefaultTargetPlatformOverride = platform;
  tester.view
    ..devicePixelRatio = dpr
    ..physicalSize = size * dpr;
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
  testWidgets('D07: desktop Z-Library loads entries, signs in and searches', (
    tester,
  ) async {
    final state = await _start(
      tester,
      _state(_transport()),
      size: const Size(1440, 900),
      dpr: 1,
      platform: TargetPlatform.macOS,
    );
    await _press(tester, 'nav-zlibrary');
    expect(_keyed('zlibrary-view'), findsOneWidget);
    expect(state.zlibraryEntriesFromCloud, isTrue);
    expect(_keyed('zlib-entry-a'), findsOneWidget);

    await _enter(tester, 'zlib-email', 'reader@test.dev');
    await _enter(tester, 'zlib-password', 's3cret');
    await _press(tester, 'zlib-login');
    expect(state.zlibrarySession, isNotNull);

    await _enter(tester, 'zlib-search', '光的边界');
    await _press(tester, 'zlib-search-submit');
    expect(state.zlibraryResults, hasLength(1));
    expect(_keyed('zlib-book-42'), findsOneWidget);
    expect(_keyed('zlib-download-42'), findsOneWidget);
  });

  testWidgets('D07: custom entry validates HTTPS before use', (tester) async {
    final state = await _start(
      tester,
      _state(_transport()),
      size: const Size(1440, 900),
      dpr: 1,
      platform: TargetPlatform.macOS,
    );
    await _press(tester, 'nav-zlibrary');
    await _enter(tester, 'zlib-custom-url', 'http://remote.test');
    await _press(tester, 'zlib-custom-apply');
    expect(state.zlibraryMessageIsError, isTrue);
    expect(state.zlibraryMessage, contains('有效'));

    await _enter(tester, 'zlib-custom-url', 'https://mine.test/library');
    await _press(tester, 'zlib-custom-apply');
    expect(state.zlibraryEntry?.url, 'https://mine.test');
    expect(state.zlibraryMessageIsError, isFalse);
    expect(_keyed('zlibrary-view'), findsOneWidget);
  });

  testWidgets('M07: mobile library opens the Z-Library page', (tester) async {
    final state = await _start(
      tester,
      _state(_transport()),
      size: const Size(393, 852),
      dpr: 3,
      platform: TargetPlatform.android,
    );
    await _press(tester, 'mobile-nav-library');
    await _press(tester, 'mobile-zlibrary-open');
    expect(find.byType(MobileZLibraryPage), findsOneWidget);
    expect(_keyed('mobile-zlibrary-scroll'), findsOneWidget);
    expect(_keyed('zlibrary-view'), findsOneWidget);
    expect(state.zlibraryEntriesFromCloud, isTrue);
    expect(tester.takeException(), isNull);
  });
}
