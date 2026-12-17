import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/native_sdk.dart';
import 'package:moyue_app/core/sdk.dart';
import 'package:moyue_app/state/app_state.dart';
import 'package:moyue_app/theme/moyue_theme.dart';

class _AuthSdk extends MemorySdk {
  _AuthSdk(this.result);

  final Object result;

  @override
  bool get isDemo => false;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    if (method == 'sync_pull') return {'books': 0};
    if (method == 'storage_list_books') return <String, dynamic>{};
    if (method == 'storage_quota') return {'usedBytes': 0, 'quotaBytes': 10};
    if (method == 'library_list') return [];
    expect(method, 'auth_register');
    expect(request, {'email': 'reader@example.test', 'password': 'secret123'});
    if (result is MoyueSdkException) throw result;
    return result;
  }
}

void main() {
  test(
    'registration establishes a session or asks for email confirmation',
    () async {
      final signedIn = AppState(
        _AuthSdk({
          'status': 'signed_in',
          'user_id': 'reader-id',
          'email': 'reader@example.test',
          'expires_at_ms': 1800000000000,
        }),
      );
      final confirmation = AppState(
        _AuthSdk({'status': 'confirmation_required'}),
      );
      addTearDown(signedIn.dispose);
      addTearDown(confirmation.dispose);

      await signedIn.register(' reader@example.test ', 'secret123');
      expect(signedIn.session?.email, 'reader@example.test');
      expect(signedIn.authMessage, '注册成功，已登录');

      await confirmation.register('reader@example.test', 'secret123');
      expect(confirmation.session, isNull);
      expect(confirmation.authMessage, '请查收注册确认邮件');
    },
  );

  test(
    'registration distinguishes an existing email from invalid input and network failure',
    () async {
      const cases = {
        MoyueSdkException('http', 'HTTP 409', status: 409): '该邮箱已注册，请直接登录',
        MoyueSdkException('http', 'HTTP 400', status: 400): '注册信息无效',
        MoyueSdkException('network', 'network request failed'): '无法连接墨阅云',
      };
      for (final MapEntry(key: error, value: message) in cases.entries) {
        final state = AppState(_AuthSdk(error));
        addTearDown(state.dispose);
        await state.register('reader@example.test', 'secret123');
        expect(state.session, isNull);
        expect(state.authMessage, startsWith(message));

        state.clearAuthMessage();
        expect(state.authMessage, isNull);
      }
    },
  );

  test(
    'local TXT progress and annotations survive reopening the adapter',
    () async {
      final temp = await Directory.systemTemp.createTemp('moyue-local-test-');
      addTearDown(() => temp.delete(recursive: true));
      final bookFile = await File(
        '${temp.path}/读本.txt',
      ).writeAsString(List.filled(35, '北面的窗户把一个平静的午后收入纸上。').join('\n'));
      final stateFile = File('${temp.path}/library.json');
      final state = AppState(await MemorySdk.openLocal(stateFile));
      await state.initialize();
      await state.importBook(bookFile.path);
      final book = state.focusedBook!;
      expect(book.title, '读本');
      await state.openBook(book);
      expect(state.frame?.text, contains('北面的窗户'));
      await state.turnPage(1);
      await state.addNote('在第二页继续');
      await state.closeBook();
      state.dispose();

      final resumed = AppState(await MemorySdk.openLocal(stateFile));
      addTearDown(resumed.dispose);
      await resumed.initialize();
      final imported = resumed.books.singleWhere(
        (item) => item.hash == book.hash,
      );
      expect(imported.currentPage, 2);
      resumed.setDesktopReaderMode(DesktopReaderMode.dualPageSpread);
      await resumed.openBook(imported);
      expect(resumed.position?.page, 1);
      expect(resumed.notes.single.note, '在第二页继续');
      await resumed.deleteNote(resumed.notes.single);
      expect(resumed.notes, isEmpty);
    },
  );

  test('demo pairing rejects invalid, mismatched and expired codes', () async {
    var now = DateTime.utc(2026, 12, 8);
    final sdk = MemorySdk(clock: () => now);
    final state = AppState(sdk, clock: () => now);
    addTearDown(state.dispose);
    await state.initialize();
    await state.confirmPair('U2345678');
    expect(state.pairMessage, contains('8 位'));
    await state.login('reader@example.test', 'local-password');
    final firstCode = state.demoPairCode!;
    final wrongCode = firstCode == '12345678' ? '23456789' : '12345678';
    await state.confirmPair(wrongCode);
    expect(state.pairMessage, contains('不匹配'));
    now = now.add(const Duration(minutes: 6));
    await state.confirmPair(firstCode);
    expect(state.pairMessage, contains('失效'));
    await state.renewDemoPair();
    final validCode = state.demoPairCode!;
    await state.confirmPair(
      '${validCode.substring(0, 4)}-${validCode.substring(4).toLowerCase()}',
    );
    expect(state.pairMessage, '模拟配对成功');
    expect(state.demoPairExpiresAt, isNull);
    expect(state.session?.email, 'reader@example.test');
  });

  test('the default secondary color meets 4.5:1 on v3 paper', () {
    final tokens = MoyueThemeTokens.avantGarde;
    final contrast =
        (tokens.paper.computeLuminance() + .05) /
        (tokens.muted.computeLuminance() + .05);
    expect(contrast, greaterThanOrEqualTo(4.5));
  });

  const libraryPath = String.fromEnvironment('MOYUE_TEST_NATIVE_LIBRARY');
  if (libraryPath.isNotEmpty) {
    test(
      'dart:ffi round trip supports native render, spread and notes',
      () async {
        final temp = await Directory.systemTemp.createTemp(
          'moyue-native-test-',
        );
        addTearDown(() => temp.delete(recursive: true));
        const local = 'http://127.0.0.1:1';
        final sdk = await NativeSdk.open(
          libraryPath: libraryPath,
          databasePath: '${temp.path}/library.sqlite3',
          apiBase: '$local/api',
          authBase: local,
        );
        addTearDown(sdk.dispose);
        final file = await File(
          '${temp.path}/reader.txt',
        ).writeAsString('A bright lamp lit the stairway.\n\n' * 220);
        final book =
            await sdk.call('library_import_file', {'path': file.path}) as Json;
        const style = {
          'width': 440,
          'height': 620,
          'font_size_px': 22,
          'line_spacing_percent': 170,
          'margin_horizontal_px': 40,
          'margin_vertical_px': 36,
          'font_face': '',
          'dpi': 96,
          'theme': 'xuan_white',
        };
        final opened =
            await sdk.call('reader_open', {
                  'book_hash': book['book_hash'],
                  'style': style,
                })
                as Json;
        final handle = opened['handle'] as int;
        final rendered =
            await sdk.call('reader_render_page', {'handle': handle, 'page': 1})
                as Json;
        final frame = ReaderFrame.fromJson(rendered);
        expect(frame.pixels?.length, 440 * 620 * 4);
        expect(frame.position.page, 1);
        expect((await sdk.previewPage(file.path, style, 2))['page'], 2);
        final shelf = await sdk.call('library_list') as List;
        expect((shelf.single as Json)['current_page'], 2);
        final note =
            await sdk.call('reader_save_note', {
                  'handle': handle,
                  'edit': {
                    'kind': 'annotation',
                    'xpointer0': frame.position.xpointer,
                    'xpointer1': frame.position.xpointer,
                    'note': 'In the margin',
                  },
                })
                as Json;
        expect(note['note'], 'In the margin');
        await sdk.call('reader_close', {'handle': handle});
      },
    );
  }
}
