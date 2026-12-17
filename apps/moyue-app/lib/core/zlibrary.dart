import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

/// Mirrors shown before the cloud answers, and when it cannot be reached.
const defaultZLibraryEntries = <({String id, String name, String url})>[
  (id: 'z-library-sk', name: 'Z-Library', url: 'https://z-library.sk'),
  (id: 'z-lib-gd', name: 'Z-Lib GD', url: 'https://z-lib.gd'),
  (id: 'z-lib-fm', name: 'Z-Lib FM', url: 'https://z-lib.fm'),
  (id: 'singlelogin-re', name: 'Singlelogin', url: 'https://singlelogin.re'),
];

/// One Z-Library entry as published by the 墨阅云 monitor.
class ZLibraryEntry {
  const ZLibraryEntry({
    required this.id,
    required this.name,
    required this.url,
    this.status = 'unknown',
    this.latencyMs,
    this.custom = false,
  });

  factory ZLibraryEntry.fromJson(JsonLike json) => ZLibraryEntry(
    id: '${json['id'] ?? ''}',
    name: '${json['name'] ?? ''}',
    url: '${json['url'] ?? ''}',
    status: '${json['status'] ?? 'unknown'}',
    latencyMs: (json['latency_ms'] as num?)?.toInt(),
  );

  factory ZLibraryEntry.fallback(({String id, String name, String url}) raw) =>
      ZLibraryEntry(id: raw.id, name: raw.name, url: raw.url);

  final String id;
  final String name;
  final String url;
  final String status;
  final int? latencyMs;
  final bool custom;

  Uri get origin => Uri.parse(url);

  bool get online => status == 'online';

  ZLibraryEntry copyWith({
    String? id,
    String? name,
    String? url,
    String? status,
    int? latencyMs,
    bool? custom,
  }) => ZLibraryEntry(
    id: id ?? this.id,
    name: name ?? this.name,
    url: url ?? this.url,
    status: status ?? this.status,
    latencyMs: latencyMs ?? this.latencyMs,
    custom: custom ?? this.custom,
  );
}

/// The mirror list plus where it came from.
class ZLibraryEntries {
  const ZLibraryEntries({
    required this.entries,
    this.source = 'local',
    this.updatedAt,
    this.fromCloud = false,
  });

  factory ZLibraryEntries.local({String? note}) => ZLibraryEntries(
    entries: [
      for (final raw in defaultZLibraryEntries) ZLibraryEntry.fallback(raw),
    ],
    source: note ?? '本地默认入口',
  );

  final List<ZLibraryEntry> entries;
  final String source;
  final String? updatedAt;
  final bool fromCloud;
}

/// A signed-in Z-Library session. Cookies stay in memory and never leave the
/// device: the cloud never sees them.
class ZLibrarySession {
  const ZLibrarySession({
    required this.entry,
    required this.cookie,
    this.userId,
    this.email,
  });

  final ZLibraryEntry entry;
  final String cookie;
  final String? userId;
  final String? email;
}

/// One search result with its direct download address.
class ZLibraryBook {
  const ZLibraryBook({
    required this.id,
    required this.hash,
    required this.title,
    this.author = '',
    this.year = '',
    this.extension = '',
    this.sizeBytes,
    this.coverUrl,
  });

  factory ZLibraryBook.fromJson(JsonLike json) => ZLibraryBook(
    id: '${json['id'] ?? ''}',
    hash: '${json['hash'] ?? ''}',
    title: '${json['title'] ?? ''}'.trim(),
    author: _author(json['author']),
    year: '${json['year'] ?? ''}',
    extension: '${json['extension'] ?? ''}'.toUpperCase(),
    sizeBytes: (json['filesize'] as num?)?.toInt(),
    coverUrl: json['cover'] is String ? json['cover'] as String : null,
  );

  static String _author(Object? value) => switch (value) {
    final String name => name,
    final List<Object?> names => names.join(', '),
    _ => '',
  };

  final String id;
  final String hash;
  final String title;
  final String author;
  final String year;
  final String extension;
  final int? sizeBytes;
  final String? coverUrl;

  bool get canDownload => id.isNotEmpty && hash.isNotEmpty && title.isNotEmpty;

  String get displaySize {
    final bytes = sizeBytes;
    if (bytes == null || bytes <= 0) return extension;
    const units = ['B', 'KB', 'MB', 'GB'];
    var value = bytes.toDouble();
    var unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit++;
    }
    final text = value >= 10 || unit == 0
        ? value.round().toString()
        : value.toStringAsFixed(1);
    return '$text ${units[unit]}';
  }
}

/// Thrown when the mirror answered but the request was rejected.
class ZLibraryException implements Exception {
  const ZLibraryException(this.code, this.message);

  final String code;
  final String message;

  @override
  String toString() => message;
}

typedef JsonLike = Map<String, dynamic>;

class ZLibraryResponse {
  const ZLibraryResponse({
    required this.status,
    required this.body,
    this.headers = const {},
    this.cookies = const [],
  });

  final int status;
  final Uint8List body;
  final Map<String, String> headers;
  final List<String> cookies;

  bool get ok => status >= 200 && status < 300;

  String get text => utf8.decode(body, allowMalformed: true);

  JsonLike? get json {
    try {
      final decoded = jsonDecode(text);
      return decoded is JsonLike ? decoded : null;
    } on FormatException {
      return null;
    }
  }

  String? header(String name) {
    final lower = name.toLowerCase();
    for (final entry in headers.entries) {
      if (entry.key.toLowerCase() == lower) return entry.value;
    }
    return null;
  }
}

class ZLibraryRequest {
  const ZLibraryRequest(
    this.method,
    this.uri, {
    this.headers = const {},
    this.body,
    this.followRedirects = true,
  });

  final String method;
  final Uri uri;
  final Map<String, String> headers;
  final List<int>? body;
  final bool followRedirects;

  ZLibraryRequest withCookie(String cookie) => ZLibraryRequest(
    method,
    uri,
    headers: {...headers, if (cookie.isNotEmpty) 'cookie': cookie},
    body: body,
    followRedirects: followRedirects,
  );
}

/// Transport seam so tests can drive the client without a local socket.
abstract class ZLibraryTransport {
  Future<ZLibraryResponse> send(ZLibraryRequest request);

  Future<void> download(
    ZLibraryRequest request,
    File target, {
    void Function(int received, int? total)? onProgress,
  });

  void close();
}

/// Talks to Z-Library through [dart:io]'s [HttpClient] from this device only.
class IoZLibraryTransport implements ZLibraryTransport {
  IoZLibraryTransport({
    HttpClient Function()? clientFactory,
    Duration timeout = const Duration(seconds: 30),
  }) : timeout = timeout,
       _client =
           clientFactory?.call() ?? (HttpClient()..connectionTimeout = timeout);

  final HttpClient _client;
  final Duration timeout;
  static const _maxJsonBytes = 4 * 1024 * 1024;

  @override
  Future<ZLibraryResponse> send(ZLibraryRequest request) async {
    final response = await _execute(request).timeout(timeout);
    final bytes = await _collect(response, _maxJsonBytes).timeout(timeout);
    return ZLibraryResponse(
      status: response.statusCode,
      body: bytes,
      headers: {
        for (final name in [
          'content-type',
          'location',
          'set-cookie',
          'content-length',
        ])
          if (response.headers.value(name) case final String value) name: value,
      },
      cookies: [
        for (final cookie in response.cookies) '${cookie.name}=${cookie.value}',
      ],
    );
  }

  @override
  Future<void> download(
    ZLibraryRequest request,
    File target, {
    void Function(int received, int? total)? onProgress,
  }) async {
    final response = await _execute(request).timeout(timeout);
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw ZLibraryException(
        'download_failed',
        '下载失败（HTTP ${response.statusCode}）',
      );
    }
    final type = response.headers.contentType?.mimeType ?? '';
    if (type.contains('text/html')) {
      throw const ZLibraryException('login_required', '入口返回了登录页，请重新登录后再下载');
    }
    final total = response.contentLength > 0 ? response.contentLength : null;
    final sink = target.openWrite();
    var received = 0;
    try {
      await for (final chunk in response.timeout(timeout)) {
        sink.add(chunk);
        received += chunk.length;
        onProgress?.call(received, total);
      }
    } finally {
      await sink.close();
    }
    if (received == 0) {
      throw const ZLibraryException('download_failed', '入口返回了空文件');
    }
  }

  Future<HttpClientResponse> _execute(ZLibraryRequest request) async {
    final uri = request.uri;
    final client = _client;
    final open = await (request.method.toUpperCase() == 'POST'
        ? client.postUrl(uri)
        : client.getUrl(uri));
    open.followRedirects = request.followRedirects;
    request.headers.forEach(open.headers.set);
    if (request.body case final List<int> body) {
      open.contentLength = body.length;
      open.add(body);
    }
    return open.close();
  }

  Future<Uint8List> _collect(HttpClientResponse response, int limit) async {
    final builder = BytesBuilder(copy: false);
    await for (final chunk in response) {
      builder.add(chunk);
      if (builder.length > limit) {
        throw const ZLibraryException('too_large', '入口响应过大');
      }
    }
    return builder.takeBytes();
  }

  @override
  void close() => _client.close(force: true);
}

/// Client-side Z-Library protocol. The device connects to the chosen entry
/// directly; the 墨阅云 endpoint only ever returns the mirror list.
class ZLibraryClient {
  ZLibraryClient({
    ZLibraryTransport? transport,
    Uri? cloudApiBase,
    this.timeout = const Duration(seconds: 20),
  }) : _transport = transport ?? IoZLibraryTransport(),
       cloudApiBase =
           cloudApiBase ??
           Uri.parse(
             const String.fromEnvironment(
               'MOYUE_API_BASE',
               defaultValue: 'https://me.chen-cn.top/api',
             ),
           );

  final ZLibraryTransport _transport;
  final Uri cloudApiBase;
  final Duration timeout;

  /// Fetches the monitor list, falling back to the bundled mirrors.
  Future<ZLibraryEntries> fetchEntries() async {
    final uri = cloudApiBase.replace(
      path: '${cloudApiBase.path}/zlibrary/entries',
    );
    try {
      final response = await _transport
          .send(
            ZLibraryRequest(
              'GET',
              uri,
              headers: const {'accept': 'application/json'},
            ),
          )
          .timeout(timeout);
      final json = response.json;
      if (!response.ok || json == null) {
        return ZLibraryEntries.local(note: '云端入口不可用，使用本地默认入口');
      }
      final raw = json['entries'];
      final entries = <ZLibraryEntry>[
        if (raw is List)
          for (final item in raw)
            if (item is JsonLike) ZLibraryEntry.fromJson(item),
      ].where((entry) => _validEntry(entry.url)).toList();
      if (entries.isEmpty) {
        return ZLibraryEntries.local(note: '云端未返回入口，使用本地默认入口');
      }
      return ZLibraryEntries(
        entries: entries,
        source: '${json['source'] ?? 'cloud'}',
        updatedAt: json['updated_at'] as String?,
        fromCloud: true,
      );
    } catch (_) {
      return ZLibraryEntries.local(note: '无法连接墨阅云，使用本地默认入口');
    }
  }

  /// Signs in with the account form used by Z-Library's personal domains.
  Future<ZLibrarySession> signIn(
    ZLibraryEntry entry,
    String email,
    String password,
  ) async {
    _requireSecureOrigin(entry);
    final response = await _transport
        .send(
          ZLibraryRequest(
            'POST',
            _uri(entry, '/eapi/user/login'),
            headers: const {
              'content-type': 'application/x-www-form-urlencoded',
              'accept': 'application/json',
            },
            body: utf8.encode(
              'email=${Uri.encodeQueryComponent(email)}'
              '&password=${Uri.encodeQueryComponent(password)}',
            ),
          ),
        )
        .timeout(timeout);
    final json = response.json;
    if (json == null) {
      throw const ZLibraryException('login_failed', '入口返回了无法识别的响应');
    }
    final success =
        json['success'] == true ||
        json['success'] == 1 ||
        json['success'] == '1' ||
        (json['success'] == null && json['user'] is JsonLike);
    if (!response.ok || !success) {
      final message = json['message'] ?? json['error'] ?? '邮箱或密码不匹配';
      throw ZLibraryException('login_failed', '$message');
    }
    final user = json['user'];
    final cookie = response.cookies
        .where((value) => value.isNotEmpty)
        .join('; ');
    return ZLibrarySession(
      entry: entry,
      cookie: cookie,
      userId: user is JsonLike ? '${user['id'] ?? ''}' : null,
      email: user is JsonLike ? (user['email'] as String? ?? email) : email,
    );
  }

  /// Searches by title, author or ISBN and returns downloadable results.
  Future<List<ZLibraryBook>> search(
    ZLibrarySession session,
    String query, {
    int limit = 20,
  }) async {
    if (query.trim().isEmpty) return const [];
    final response = await _transport
        .send(
          ZLibraryRequest(
            'GET',
            _uri(session.entry, '/eapi/book/search').replace(
              queryParameters: {
                'message': query.trim(),
                'limit': '$limit',
                'page': '1',
              },
            ),
            headers: {
              'accept': 'application/json',
              if (session.cookie.isNotEmpty) 'cookie': session.cookie,
            },
          ).withCookie(session.cookie),
        )
        .timeout(timeout);
    final json = response.json;
    if (!response.ok || json == null) {
      throw ZLibraryException(
        'search_failed',
        response.status == 401
            ? '登录状态已失效，请重新登录'
            : '搜索失败（HTTP ${response.status}）',
      );
    }
    if (json['success'] == 0 || json['success'] == false) {
      throw ZLibraryException(
        'search_failed',
        '${json['message'] ?? '入口拒绝了搜索请求'}',
      );
    }
    final raw = json['books'] ?? json['results'];
    if (raw is! List) return const [];
    return [
      for (final item in raw)
        if (item is JsonLike) ZLibraryBook.fromJson(item),
    ].where((book) => book.title.isNotEmpty).toList();
  }

  /// Downloads a result straight from the mirror into [target].
  Future<void> download(
    ZLibrarySession session,
    ZLibraryBook book,
    File target, {
    void Function(int received, int? total)? onProgress,
  }) async {
    if (!book.canDownload) {
      throw const ZLibraryException('invalid_book', '这本书缺少下载标识');
    }
    _requireSecureOrigin(session.entry);
    await _transport.download(
      ZLibraryRequest(
        'GET',
        _uri(session.entry, '/dl/${book.id}/${book.hash}'),
        headers: {
          'accept': 'application/octet-stream, application/epub+zip, */*',
          if (session.cookie.isNotEmpty) 'cookie': session.cookie,
        },
      ),
      target,
      onProgress: onProgress,
    );
  }

  Uri _uri(ZLibraryEntry entry, String path) {
    final base = entry.origin;
    return base.replace(path: path, query: null, fragment: null);
  }

  bool _validEntry(String url) {
    final uri = Uri.tryParse(url);
    return uri != null &&
        (uri.scheme == 'https' ||
            (uri.scheme == 'http' && _isLoopback(uri.host)));
  }

  void _requireSecureOrigin(ZLibraryEntry entry) {
    final uri = entry.origin;
    if (uri.scheme == 'https') return;
    if (uri.scheme == 'http' && _isLoopback(uri.host)) return;
    throw const ZLibraryException('insecure_entry', '入口必须使用 HTTPS');
  }

  bool _isLoopback(String host) =>
      host == 'localhost' || host == '127.0.0.1' || host == '::1';

  /// Parses and validates a user supplied entry URL.
  ZLibraryEntry? customEntry(String input) {
    final trimmed = input.trim();
    if (trimmed.isEmpty) return null;
    final uri = Uri.tryParse(trimmed);
    if (uri == null || !_validEntry(trimmed)) return null;
    final origin = uri.origin.toString();
    return ZLibraryEntry(
      id: 'custom-${uri.host}',
      name: uri.host,
      url: origin,
      status: 'unknown',
      custom: true,
    );
  }

  void close() => _transport.close();
}
