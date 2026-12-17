import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/zlibrary.dart';
import 'package:moyue_app/state/app_state.dart';

class _FakeTransport implements ZLibraryTransport {
  final requests = <ZLibraryRequest>[];
  final routes = <String, ZLibraryResponse Function(ZLibraryRequest)>{};
  Uint8List downloadBytes = Uint8List.fromList(utf8.encode('BOOK DATA'));
  Object? downloadError;
  int? reportedTotal;

  @override
  Future<ZLibraryResponse> send(ZLibraryRequest request) async {
    requests.add(request);
    final handler = routes['${request.method} ${request.uri.path}'];
    if (handler == null) throw const SocketException('offline');
    return handler(request);
  }

  @override
  Future<void> download(
    ZLibraryRequest request,
    File target, {
    void Function(int received, int? total)? onProgress,
  }) async {
    requests.add(request);
    if (downloadError case final Object error) throw error;
    await target.writeAsBytes(downloadBytes);
    onProgress?.call(downloadBytes.length, downloadBytes.length);
  }

  @override
  void close() {}
}

ZLibraryResponse _json(
  int status,
  Object body, {
  List<String> cookies = const [],
}) => ZLibraryResponse(
  status: status,
  body: Uint8List.fromList(utf8.encode(jsonEncode(body))),
  cookies: cookies,
);

ZLibraryEntry _entry({String url = 'https://a.test'}) =>
    ZLibraryEntry(id: 'a', name: 'A', url: url);

void main() {
  group('ZLibraryClient', () {
    test('parses the cloud monitor list and keeps its order', () async {
      final transport = _FakeTransport()
        ..routes['GET /api/zlibrary/entries'] = (_) => _json(200, {
          'updated_at': '2026-12-10T08:00:00.000Z',
          'ttl_seconds': 300,
          'source': 'config',
          'entries': [
            {
              'id': 'a',
              'name': 'Mirror A',
              'url': 'https://a.test',
              'status': 'online',
              'latency_ms': 21,
            },
            {
              'id': 'b',
              'name': 'Mirror B',
              'url': 'https://b.test',
              'status': 'offline',
            },
          ],
        });
      final client = ZLibraryClient(
        transport: transport,
        cloudApiBase: Uri.parse('https://cloud.test/api'),
      );
      final listing = await client.fetchEntries();
      expect(listing.fromCloud, isTrue);
      expect(listing.source, 'config');
      expect(listing.entries.map((e) => e.url), [
        'https://a.test',
        'https://b.test',
      ]);
      expect(listing.entries.first.online, isTrue);
      expect(listing.entries.first.latencyMs, 21);
      expect(transport.requests.single.uri.path, '/api/zlibrary/entries');
    });

    test(
      'falls back to bundled mirrors when the cloud is unreachable',
      () async {
        final client = ZLibraryClient(
          transport: _FakeTransport(),
          cloudApiBase: Uri.parse('https://cloud.test/api'),
        );
        final listing = await client.fetchEntries();
        expect(listing.fromCloud, isFalse);
        expect(listing.entries.length, defaultZLibraryEntries.length);
        expect(listing.entries.first.url, 'https://z-library.sk');
        expect(listing.source, contains('本地默认入口'));
      },
    );

    test('validates custom entries and refuses insecure mirrors', () {
      final client = ZLibraryClient(transport: _FakeTransport());
      expect(
        client.customEntry('https://z-lib.gd/path?q=1')?.url,
        'https://z-lib.gd',
      );
      expect(client.customEntry('http://localhost:8080'), isNotNull);
      expect(client.customEntry('http://127.0.0.1:9000'), isNotNull);
      expect(client.customEntry('http://remote.test'), isNull);
      expect(client.customEntry('ftp://remote.test'), isNull);
      expect(client.customEntry('not a url'), isNull);
      expect(client.customEntry('  '), isNull);
    });

    test(
      'signs in with the account form and captures session cookies',
      () async {
        final transport = _FakeTransport()
          ..routes['POST /eapi/user/login'] = (request) {
            final body = utf8.decode(request.body!);
            expect(body, contains('email=reader%40test.dev'));
            expect(body, contains('password=s3cret'));
            return _json(
              200,
              {
                'success': 1,
                'user': {'id': 7, 'email': 'reader@test.dev'},
              },
              cookies: ['remix_userid=7', 'remix_userkey=abc'],
            );
          };
        final client = ZLibraryClient(transport: transport);
        final session = await client.signIn(
          _entry(),
          'reader@test.dev',
          's3cret',
        );
        expect(session.userId, '7');
        expect(session.email, 'reader@test.dev');
        expect(session.cookie, 'remix_userid=7; remix_userkey=abc');
        expect(
          transport.requests.single.headers['content-type'],
          'application/x-www-form-urlencoded',
        );
      },
    );

    test('reports rejected credentials with the mirror message', () async {
      final transport = _FakeTransport()
        ..routes['POST /eapi/user/login'] = (_) =>
            _json(200, {'success': 0, 'message': '密码不正确'});
      final client = ZLibraryClient(transport: transport);
      await expectLater(
        client.signIn(_entry(), 'reader@test.dev', 'wrong'),
        throwsA(
          isA<ZLibraryException>()
              .having((e) => e.code, 'code', 'login_failed')
              .having((e) => e.message, 'message', '密码不正确'),
        ),
      );
    });

    test(
      'searches with the session cookie and parses download results',
      () async {
        final transport = _FakeTransport()
          ..routes['GET /eapi/book/search'] = (request) {
            expect(request.uri.queryParameters['message'], '光的边界');
            expect(request.headers['cookie'], 'remix_userkey=abc');
            return _json(200, {
              'success': 1,
              'books': [
                {
                  'id': 42,
                  'hash': 'deadbeef',
                  'title': '光的边界',
                  'author': ['林照'],
                  'year': '2024',
                  'extension': 'epub',
                  'filesize': 2 * 1024 * 1024,
                },
              ],
            });
          };
        final client = ZLibraryClient(transport: transport);
        final session = ZLibrarySession(
          entry: _entry(),
          cookie: 'remix_userkey=abc',
          email: 'reader@test.dev',
        );
        final results = await client.search(session, '光的边界');
        expect(results, hasLength(1));
        expect(results.single.id, '42');
        expect(results.single.hash, 'deadbeef');
        expect(results.single.author, '林照');
        expect(results.single.extension, 'EPUB');
        expect(results.single.displaySize, '2.0 MB');
      },
    );

    test('downloads straight from the mirror into the target file', () async {
      final transport = _FakeTransport();
      final client = ZLibraryClient(transport: transport);
      final session = ZLibrarySession(
        entry: _entry(),
        cookie: 'remix_userkey=abc',
      );
      final directory = await Directory.systemTemp.createTemp('zl-dl-');
      addTearDown(() => directory.delete(recursive: true));
      final target = File('${directory.path}/book.epub');
      await client.download(
        session,
        const ZLibraryBook(
          id: '42',
          hash: 'deadbeef',
          title: '光的边界',
          extension: 'EPUB',
        ),
        target,
      );
      expect(await target.readAsString(), 'BOOK DATA');
      expect(
        transport.requests.single.uri.toString(),
        'https://a.test/dl/42/deadbeef',
      );
      expect(transport.requests.single.headers['cookie'], 'remix_userkey=abc');
    });
  });

  group('AppState Z-Library flow', () {
    late Directory directory;
    late AppState state;
    late _FakeTransport transport;

    setUp(() async {
      directory = await Directory.systemTemp.createTemp('zl-state-');
      transport = _FakeTransport();
      transport.routes['GET /api/zlibrary/entries'] = (_) => _json(200, {
        'updated_at': '2026-12-10T08:00:00.000Z',
        'ttl_seconds': 300,
        'source': 'config',
        'entries': [
          {'id': 'a', 'name': 'Mirror A', 'url': 'https://a.test'},
        ],
      });
      transport.routes['POST /eapi/user/login'] = (_) => _json(
        200,
        {
          'success': 1,
          'user': {'id': 7, 'email': 'reader@test.dev'},
        },
        cookies: ['remix_userid=7'],
      );
      transport.routes['GET /eapi/book/search'] = (_) => _json(200, {
        'success': 1,
        'books': [
          {
            'id': 42,
            'hash': 'deadbeef',
            'title': '光的边界',
            'author': '林照',
            'extension': 'txt',
            'filesize': 12,
          },
        ],
      });
      state = AppState(
        MemorySdk(),
        dataDirectory: directory,
        zlibraryClient: ZLibraryClient(
          transport: transport,
          cloudApiBase: Uri.parse('https://cloud.test/api'),
        ),
      );
    });

    tearDown(() async {
      state.dispose();
      await directory.delete(recursive: true);
    });

    test(
      'loads entries, signs in, searches and imports the download',
      () async {
        await state.loadZLibraryEntries();
        expect(state.zlibraryEntries, hasLength(1));
        expect(state.zlibraryEntriesFromCloud, isTrue);
        state.selectZLibraryEntry(state.zlibraryEntries.single);

        expect(await state.zlibraryLogin('reader@test.dev', 's3cret'), isTrue);
        expect(state.zlibrarySession?.cookie, 'remix_userid=7');

        await state.zlibrarySearch('光的边界');
        expect(state.zlibraryResults, hasLength(1));
        expect(state.zlibraryMessageIsError, isFalse);

        final imported = await state.downloadZLibraryBook(
          state.zlibraryResults.single,
        );
        expect(imported, isNotNull);
        expect(state.focusedBook?.title, '光的边界');
        expect(state.zlibraryMessage, contains('受管本地书库'));
        expect(state.zlibraryBusy, isFalse);
      },
    );

    test('rejects insecure custom entries and keeps a usable one', () {
      expect(state.useCustomZLibraryEntry('http://remote.test'), isFalse);
      expect(state.zlibraryMessageIsError, isTrue);
      expect(
        state.useCustomZLibraryEntry('https://my.z-lib.test/path'),
        isTrue,
      );
      expect(state.zlibraryEntry?.url, 'https://my.z-lib.test');
      expect(state.zlibraryEntries.first.url, 'https://my.z-lib.test');
    });

    test('surfaces credential failures without keeping a session', () async {
      transport.routes['POST /eapi/user/login'] = (_) =>
          _json(200, {'success': 0, 'message': '密码不正确'});
      state.selectZLibraryEntry(_entry());
      expect(await state.zlibraryLogin('reader@test.dev', 'wrong'), isFalse);
      expect(state.zlibrarySession, isNull);
      expect(state.zlibraryMessage, '密码不正确');
      expect(state.zlibraryMessageIsError, isTrue);
    });
  });
}
