import 'dart:async';
import 'dart:convert';
import 'dart:ffi';
import 'dart:io';
import 'dart:isolate';

import 'package:ffi/ffi.dart';

import 'models.dart';
import 'sdk.dart';

typedef _Open = Pointer<Utf8> Function(Pointer<Utf8>);
typedef _CallC = Pointer<Utf8> Function(Uint64, Pointer<Utf8>, Pointer<Utf8>);
typedef _Call = Pointer<Utf8> Function(int, Pointer<Utf8>, Pointer<Utf8>);
typedef _CloseC = Pointer<Utf8> Function(Uint64);
typedef _Close = Pointer<Utf8> Function(int);
typedef _Free = Void Function(Pointer<Utf8>);

class _Bindings {
  _Bindings(DynamicLibrary library)
    : open = library.lookupFunction<_Open, _Open>('sdk_open'),
      call = library.lookupFunction<_CallC, _Call>('sdk_call'),
      close = library.lookupFunction<_CloseC, _Close>('sdk_close'),
      free = library.lookupFunction<_Free, void Function(Pointer<Utf8>)>(
        'sdk_string_free',
      );

  final _Open open;
  final _Call call;
  final _Close close;
  final void Function(Pointer<Utf8>) free;

  String run(int? handle, String method, Json request) {
    return using((arena) {
      final args = jsonEncode(request).toNativeUtf8(allocator: arena);
      final response = switch (method) {
        'sdk_open' => open(args),
        'sdk_close' => close(handle!),
        _ => call(handle!, method.toNativeUtf8(allocator: arena), args),
      };
      if (response == nullptr) {
        throw const FormatException('Native response was empty');
      }
      try {
        return response.toDartString();
      } finally {
        free(response);
      }
    });
  }
}

void _nativeWorker((String, SendPort) startup) {
  final (path, reply) = startup;
  final _Bindings bindings;
  try {
    bindings = _Bindings(DynamicLibrary.open(path));
  } catch (_) {
    reply.send(null);
    return;
  }
  final requests = ReceivePort();
  reply.send(requests.sendPort);
  requests.listen((message) {
    final (handle, method, args, response) =
        message as (int?, String, Json, SendPort);
    try {
      final envelope = jsonDecode(bindings.run(handle, method, args)) as Json;
      final data = envelope['data'];
      if (method == 'reader_render_page' && data is Json) {
        data['pixels'] = base64Decode(data.remove('rgba_base64') as String);
      }
      response.send(envelope);
    } catch (_) {
      response.send({
        'ok': false,
        'error': {'code': 'ffi', 'message': '原生 SDK 返回了无效响应'},
      });
    }
  });
}

/// Whether a request waits on the network. Such calls can take tens of seconds
/// on a bad connection, so they run on a second worker isolate and never delay
/// opening a book or rendering a page.
bool isNetworkMethod(String method, Json args) {
  if (method == 'reader_pull_progress') return true;
  if (method == 'storage_book_cover') return args['cover_key'] != null;
  return method.startsWith('auth_') ||
      method.startsWith('pair_') ||
      method.startsWith('sync_') ||
      method.startsWith('storage_');
}

/// Adapter backed by the C ABI. Reader and library calls run on one worker
/// isolate and network calls on another, both sharing the same native profile.
class NativeSdk implements MoyueSdk {
  NativeSdk._(this._worker, this._requests, this._options);

  static Future<NativeSdk> open({
    required String libraryPath,
    required String databasePath,
    required String apiBase,
    required String authBase,
    String? anonKey,
    List<String> fontFiles = const [],
  }) async {
    final startup = ReceivePort();
    final worker = await Isolate.spawn(_nativeWorker, (
      libraryPath,
      startup.sendPort,
    ));
    final port = await startup.first as SendPort?;
    startup.close();
    if (port == null) {
      worker.kill();
      throw const MoyueSdkException('ffi', '无法加载墨阅原生 SDK 动态库');
    }
    final networkStartup = ReceivePort();
    final networkWorker = await Isolate.spawn(_nativeWorker, (
      libraryPath,
      networkStartup.sendPort,
    ));
    final networkPort = await networkStartup.first as SendPort?;
    networkStartup.close();
    if (networkPort == null) networkWorker.kill();
    final sdk =
        NativeSdk._(worker, port, {
            'api_base': apiBase,
            'auth_base': authBase,
            'anon_key': anonKey,
            'fonts_dir':
                '${File(databasePath).absolute.parent.path}${Platform.pathSeparator}fonts',
          })
          .._fontFiles = List.unmodifiable(fontFiles)
          .._networkWorker = networkPort == null ? null : networkWorker
          .._networkRequests = networkPort ?? port;
    try {
      sdk._handle =
          await sdk._send(null, 'sdk_open', {
                ...sdk._options,
                'database_path': databasePath,
              })
              as int;
      return sdk;
    } catch (_) {
      worker.kill();
      rethrow;
    }
  }

  final Isolate _worker;
  final SendPort _requests;
  final Json _options;
  late final List<String> _fontFiles;
  Isolate? _networkWorker;
  late final SendPort _networkRequests;
  final _inflight = <Future<void>>{};
  late final int _handle;
  Directory? _previewDirectory;
  int? _previewProfile;
  int? _previewReader;
  String? _previewPath;
  Json? _previewStyle;
  int _fontRevision = 0;
  int _previewFontRevision = 0;
  Future<void> _previewWork = Future.value();
  bool _disposed = false;

  @override
  bool get isDemo => false;

  Future<Object?> _send(int? handle, String method, Json args) async {
    final response = ReceivePort();
    final done = Completer<void>();
    _inflight.add(done.future);
    try {
      final target = isNetworkMethod(method, args)
          ? _networkRequests
          : _requests;
      target.send((handle, method, args, response.sendPort));
      final envelope = await response.first as Json;
      if (envelope['ok'] == true) return envelope['data'];
      final error = envelope['error'] as Json;
      throw MoyueSdkException(
        error['code'] as String,
        error['message'] as String,
        status: error['status'] as int?,
      );
    } finally {
      response.close();
      _inflight.remove(done.future);
      done.complete();
    }
  }

  @override
  Future<Object?> call(String method, [Json request = const {}]) {
    if (_disposed) throw StateError('Native SDK has been disposed');
    if (method == 'sdk_open' || method == 'sdk_close') {
      throw ArgumentError.value(method, 'method', 'Use the adapter lifecycle');
    }
    final result = _send(_handle, method, {
      if (method == 'reader_open') 'font_files': _fontFiles,
      ...request,
    });
    if (method != 'reader_import_font') return result;
    return result.then((families) {
      _fontRevision++;
      return families;
    });
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) {
    if (_disposed) throw StateError('Native SDK has been disposed');
    final result = _previewWork.then((_) => _renderPreview(path, style, page));
    _previewWork = result.then<void>((_) {}, onError: (Object _) {});
    return result;
  }

  Future<Json> _renderPreview(String path, Json style, int page) async {
    // The SDK's explicit render writes progress. The facing page uses its own
    // private SQLite profile so previews cannot change the synced location.
    final fontRevision = _fontRevision;
    if (_previewProfile case final profile?
        when _previewFontRevision != fontRevision) {
      await _send(profile, 'sdk_close', {});
      _previewProfile = null;
      _previewReader = null;
    }
    if (_previewProfile == null) {
      _previewDirectory ??= await Directory.systemTemp.createTemp(
        'moyue-spread-',
      );
      _previewProfile =
          await _send(null, 'sdk_open', {
                ..._options,
                'database_path':
                    '${_previewDirectory!.path}${Platform.pathSeparator}preview.sqlite3',
              })
              as int;
      _previewFontRevision = fontRevision;
    }
    final profile = _previewProfile!;
    if (_previewReader == null || _previewPath != path) {
      if (_previewReader case final int old) {
        await _send(profile, 'reader_close', {'handle': old});
        _previewReader = null;
      }
      final book =
          await _send(profile, 'library_import_file', {'path': path}) as Json;
      final opened =
          await _send(profile, 'reader_open', {
                'book_hash': book['book_hash'],
                'style': style,
                'font_files': _fontFiles,
              })
              as Json;
      _previewReader = opened['handle'] as int;
      _previewPath = path;
      _previewStyle = style;
    } else if (jsonEncode(_previewStyle) != jsonEncode(style)) {
      await _send(profile, 'reader_restyle', {
        'handle': _previewReader,
        'style': style,
      });
      _previewStyle = style;
    }
    return await _send(profile, 'reader_render_page', {
          'handle': _previewReader,
          'page': page,
        })
        as Json;
  }

  @override
  Future<void> dispose() async {
    if (_disposed) return;
    _disposed = true;
    try {
      await _previewWork;
      await Future.wait(_inflight.toList());
      try {
        await _send(_handle, 'sdk_close', {});
      } finally {
        if (_previewProfile case final int profile) {
          await _send(profile, 'sdk_close', {});
        }
      }
    } finally {
      _worker.kill();
      _networkWorker?.kill();
      await _previewDirectory?.delete(recursive: true);
    }
  }
}
