import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/painting.dart';

import 'demo_books.dart';
import 'models.dart';
import 'sdk.dart';

const crockfordAlphabet = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';

String normalizePairCode(String input) => input
    .trim()
    .toUpperCase()
    .replaceAll(RegExp(r'[\s-]'), '')
    .replaceAll('O', '0')
    .replaceAll(RegExp('[IL]'), '1');

/// Whether [code] is a complete eight-character Crockford Base32 pairing code.
bool isPairCode(String code) =>
    code.length == 8 && code.split('').every(crockfordAlphabet.contains);

/// Extracts the eight-character pairing code from a typed code or a pairing
/// link such as `moyue://pair?code=ABCD-EFGH` and
/// `https://me.chen-cn.top/pair?code=ABCDEFGH`.
String? extractPairCode(String input) {
  final trimmed = input.trim();
  if (trimmed.isEmpty) return null;
  final direct = normalizePairCode(trimmed);
  if (isPairCode(direct)) return direct;
  final uri = Uri.tryParse(trimmed);
  if (uri == null || !uri.hasQuery || !_isPairingLink(uri)) return null;
  final code = uri.queryParameters['code'] ?? uri.queryParameters['pair_code'];
  if (code == null) return null;
  final normalized = normalizePairCode(code);
  return isPairCode(normalized) ? normalized : null;
}

bool _isPairingLink(Uri uri) => switch (uri.scheme) {
  'moyue' => uri.host == 'pair',
  'http' || 'https' => uri.path == '/pair' || uri.path == '/pair/',
  _ => false,
};

class _DemoReader {
  _DemoReader(this.hash, this.pages, this.page, this.style);

  final String hash;
  final List<String> pages;
  int page;
  Json style;

  static final _wordPattern = RegExp(
    r'[\u{3400}-\u{9fff}\u{f900}-\u{faff}\u{20000}-\u{323af}]|(?:(?![\u{3400}-\u{9fff}\u{f900}-\u{faff}\u{20000}-\u{323af}])[\p{L}\p{N}\p{M}])+|[^\s]',
    unicode: true,
  );

  List<Json> words(int page) {
    final text = pages[page];
    final x = (style['margin_horizontal_px'] as num? ?? 0).toDouble();
    final y = (style['margin_vertical_px'] as num? ?? 0).toDouble();
    final width = (style['width'] as num? ?? 620).toDouble();
    final height = (style['height'] as num? ?? 620).toDouble();
    final painter = TextPainter(
      text: TextSpan(
        text: text,
        style: TextStyle(
          fontFamily: (style['font_face'] as String?)?.isNotEmpty == true
              ? style['font_face'] as String
              : null,
          fontSize: (style['font_size_px'] as num? ?? 22).toDouble(),
          height: (style['line_spacing_percent'] as num? ?? 170) / 100,
        ),
      ),
      textDirection: TextDirection.ltr,
    )..layout(maxWidth: max(1, width - x * 2));
    try {
      return [
        for (final token in _wordPattern.allMatches(text))
          {
            'text': token.group(0),
            'start_xpointer': 'page:$page:${token.start}',
            'end_xpointer': 'page:$page:${token.end}',
            'text_start': token.start,
            'text_end': token.end,
            'rects': [
              for (final box in painter.getBoxesForSelection(
                TextSelection(baseOffset: token.start, extentOffset: token.end),
              ))
                if (box.right + x > 0 &&
                    box.bottom + y > 0 &&
                    box.left + x < width &&
                    box.top + y < height)
                  {
                    'x': max(0, box.left + x),
                    'y': max(0, box.top + y),
                    'width': min(width, box.right + x) - max(0, box.left + x),
                    'height': min(height, box.bottom + y) - max(0, box.top + y),
                  },
            ],
          },
      ];
    } finally {
      painter.dispose();
    }
  }

  int? resolve(String anchor) {
    final match = RegExp(r'^page:(\d+)(?::(\d+))?$').firstMatch(anchor);
    if (match == null) return null;
    final target = int.tryParse(match[1]!);
    final offset = int.tryParse(match[2] ?? '0');
    if (target == null ||
        target >= pages.length ||
        offset == null ||
        offset > pages[target].length) {
      return null;
    }
    return target;
  }

  List<Json> search(String query, int? maxResults) {
    query = query.trim();
    if (query.runes.take(257).length > 256) {
      throw const MoyueSdkException('invalid', '搜索内容不能超过 256 字');
    }
    final limit = (maxResults ?? 100).clamp(0, 1000);
    if (query.isEmpty || limit == 0) return [];
    final needle = RegExp(
      query.split(RegExp(r'\s+')).map(RegExp.escape).join(r'\s+'),
      caseSensitive: false,
      unicode: true,
    );
    final separator = hash.startsWith('demo-') ? '\n' : '';
    final text = pages.join(separator);
    final starts = <int>[0];
    for (final page in pages) {
      starts.add(starts.last + page.length + separator.length);
    }
    final results = <Json>[];
    var page = 0;
    final geometry = <int, List<Json>>{};
    for (final match in needle.allMatches(text).take(limit)) {
      while (starts[page + 1] <= match.start) {
        page++;
      }
      var endPage = page;
      while (starts[endPage + 1] < match.end) {
        endPage++;
      }
      final firstWords = geometry.putIfAbsent(page, () => words(page));
      final lastWords = geometry.putIfAbsent(endPage, () => words(endPage));
      final first = firstWords.firstWhere(
        (word) => (word['text_end'] as int) > match.start - starts[page],
      );
      final last = lastWords.lastWhere(
        (word) => (word['text_start'] as int) < match.end - starts[endPage],
      );
      final snippetStart = max(0, match.start - 25);
      final snippetEnd = min(text.length, match.end + 45);
      results.add({
        'page': page,
        'xpointer': first['start_xpointer'],
        'end_xpointer': last['end_xpointer'],
        'snippet': text
            .substring(snippetStart, snippetEnd)
            .replaceAll(RegExp(r'\s+'), ' '),
        'rects': [
          for (final word in firstWords)
            if ((word['text_end'] as int) > match.start - starts[page] &&
                (word['text_start'] as int) < match.end - starts[page])
              ...word['rects'] as List,
        ],
      });
      geometry.removeWhere((key, _) => key < page);
    }
    return results;
  }

  Json position(int page) => {
    'page': page,
    'page_count': pages.length,
    'xpointer': 'page:$page',
    'fraction': (page + 1) / pages.length,
  };

  Json frame(int page) => {...position(page), 'text': pages[page]};
}

/// Offline SDK adapter. With a state file, notes and reading progress survive
/// relaunch. Auth and cloud responses are simulations confined to this adapter.
class MemorySdk implements MoyueSdk {
  MemorySdk({File? stateFile, DateTime Function()? clock})
    : _stateFile = stateFile,
      _clock = clock ?? DateTime.now;

  static Future<MemorySdk> openLocal(File stateFile) async {
    final sdk = MemorySdk(stateFile: stateFile);
    if (await stateFile.exists()) {
      try {
        final data = jsonDecode(await stateFile.readAsString()) as Json;
        final books = (data['books'] as Json).map(
          (hash, value) => MapEntry(hash, value as Json),
        );
        final notes = (data['notes'] as Json).map(
          (hash, value) => MapEntry(hash, List<Json>.from(value as List)),
        );
        sdk._books
          ..clear()
          ..addAll(books);
        sdk._notes.addAll(notes);
      } on FormatException {
        throw const MoyueSdkException('data', '本地演示书库记录无法读取');
      } on TypeError {
        throw const MoyueSdkException('data', '本地演示书库记录格式无效');
      }
    }
    return sdk;
  }

  final File? _stateFile;
  final DateTime Function() _clock;
  final _books = demoLibrary();
  final _notes = <String, List<Json>>{};
  final _readers = <int, _DemoReader>{};
  int _nextReader = 0;
  final _random = Random.secure();
  Future<void> _write = Future.value();
  Json? _session;
  Json? _pair;
  DateTime? _expires;
  Json? _pairedSession;

  @override
  bool get isDemo => true;

  Future<void> _persist() {
    final file = _stateFile;
    if (file == null) return Future.value();
    final data = jsonEncode({'books': _books, 'notes': _notes});
    final previous = _write;
    final next = () async {
      try {
        await previous;
      } on FileSystemException {
        // A later snapshot can recover from a failed earlier write.
      }
      await file.parent.create(recursive: true);
      final temporary = File('${file.path}.tmp');
      await temporary.writeAsString(data, flush: true);
      await temporary.rename(file.path);
    }();
    return _write = next;
  }

  String _randomString(int length) => List.generate(
    length,
    (_) => crockfordAlphabet[_random.nextInt(crockfordAlphabet.length)],
  ).join();

  Json _signIn(Json request) {
    final email = (request['email'] as String).trim();
    final password = request['password'] as String;
    if (!RegExp(r'^[^\s@]+@[^\s@]+\.[^\s@]+$').hasMatch(email) ||
        password.length < 6) {
      throw const MoyueSdkException('invalid', '请输入有效邮箱和至少 6 位密码');
    }
    return _session = {
      'email': email,
      'user_id': 'local-demo',
      'expires_at_ms': _clock()
          .add(const Duration(hours: 1))
          .millisecondsSinceEpoch,
    };
  }

  bool get _pairExpired => !(_expires?.isAfter(_clock()) ?? false);

  Future<List<String>> _pages(String path) async {
    final content = (await File(path).readAsString()).trim();
    if (content.isEmpty) {
      throw const MoyueSdkException('data', '文本文件没有可阅读的内容');
    }
    final units = content.runes.toList();
    return [
      for (var start = 0; start < units.length; start += 380)
        String.fromCharCodes(units, start, min(start + 380, units.length)),
    ];
  }

  Json _book(String hash) =>
      _books[hash] ?? (throw const MoyueSdkException('not_found', '未找到这本书'));

  _DemoReader _reader(Json request) =>
      _readers[request['handle']] ??
      (throw const MoyueSdkException('not_found', '阅读会话已关闭'));

  Future<Json> _import(String path) async {
    final file = File(path).absolute;
    final name = file.uri.pathSegments.last;
    if (!name.toLowerCase().endsWith('.txt')) {
      throw const MoyueSdkException('invalid', '离线适配器支持导入 UTF-8 TXT');
    }
    final pages = await _pages(file.path);
    final hash = Uri.file(file.path).toString();
    final book = _books.putIfAbsent(
      hash,
      () => {
        'book_hash': hash,
        'title': name.substring(0, name.length - 4),
        'author': '',
        'format': 'TXT',
        'local_path': file.path,
      },
    );
    book['total_pages'] = pages.length;
    await _persist();
    return {...book};
  }

  Future<Json> _render(_DemoReader reader, int? target) async {
    if (target != null) {
      if (target < 0 || target >= reader.pages.length) {
        throw const MoyueSdkException('invalid', '页码超出书籍范围');
      }
      reader.page = target;
      _book(reader.hash)['current_page'] = target + 1;
      await _persist();
    }
    return reader.frame(reader.page);
  }

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    switch (method) {
      case 'library_list':
        return _books.values.map((book) => {...book}).toList();
      case 'library_import_file':
        return _import(request['path'] as String);
      case 'library_update_book':
        final book = _book(request['book_hash'] as String);
        final patch = request['patch'] as Json;
        for (final name in [
          'title',
          'author',
          'tags',
          'metadata_json',
          'reading_status',
          'cover_hash',
        ]) {
          if (patch[name] != null) book[name] = patch[name];
        }
        if (patch['update_group'] == true) {
          book['group_id'] = patch['group_id'];
          book['group_name'] = patch['group_name'];
        }
        await _persist();
        return {...book};
      case 'library_delete_book':
        final hash = request['book_hash'] as String;
        _book(hash);
        _books.remove(hash);
        _notes.remove(hash);
        _readers.removeWhere((_, reader) => reader.hash == hash);
        await _persist();
        return null;
      case 'reader_list_fonts':
        return const <String>[];
      case 'reader_open':
        final hash = request['book_hash'] as String;
        final book = _book(hash);
        final pages = switch (book['local_path']) {
          final String path => await _pages(path),
          _ => [
            for (var i = 0; i < 18; i++)
              [
                for (var j = 0; j < 3; j++)
                  demoPassages[(i + j) % demoPassages.length],
              ].join('\n\n'),
          ],
        };
        final page = ((book['current_page'] as int? ?? 1) - 1).clamp(
          0,
          pages.length - 1,
        );
        final reader = _DemoReader(
          hash,
          pages,
          page,
          request['style'] as Json? ?? {},
        );
        final handle = ++_nextReader;
        _readers[handle] = reader;
        return {
          'handle': handle,
          ...reader.position(page),
          'resume_failed': false,
        };
      case 'reader_close':
        _reader(request);
        _readers.remove(request['handle']);
        return null;
      case 'reader_render_page':
        return _render(_reader(request), request['page'] as int?);
      case 'reader_page_words':
        final reader = _reader(request);
        final page = request['page'] as int? ?? reader.page;
        if (page < 0 || page >= reader.pages.length) {
          throw const MoyueSdkException('invalid', '页码超出范围');
        }
        return reader.words(page);
      case 'reader_search_text':
        return _reader(
          request,
        ).search(request['query'] as String, request['max_results'] as int?);
      case 'reader_resolve_pages':
        return (request['xpointers'] as List)
            .cast<String>()
            .map(_reader(request).resolve)
            .toList();
      case 'reader_restyle':
        final reader = _reader(request);
        reader.style = request['style'] as Json;
        return reader.position(reader.page);
      case 'reader_goto_xpointer':
        final reader = _reader(request);
        final anchor = request['xpointer'] as String;
        final target = reader.resolve(anchor);
        if (target == null) {
          throw const MoyueSdkException('invalid', '无效的阅读位置');
        }
        await _render(reader, target);
        return reader.position(target);
      case 'reader_toc':
        final reader = _reader(request);
        const chapters = ['开篇', '屋檐下', '光的方向', '未寄的信', '回声', '尾声'];
        return [
          for (var i = 0; i < reader.pages.length; i += 3)
            {
              'title': reader.hash.startsWith('demo-')
                  ? chapters[i ~/ 3]
                  : '第 ${i + 1} 页',
              'page': i,
              'level': 0,
              'xpointer': 'page:$i',
            },
        ];
      case 'reader_list_notes':
        return List<Json>.of(_notes[_reader(request).hash] ?? []);
      case 'reader_save_note':
        final notes = _notes.putIfAbsent(_reader(request).hash, () => []);
        final edit = request['edit'] as Json;
        final id = edit['id'] as String? ?? _randomString(20);
        final draft = {...edit, 'id': id, 'cfi': null};
        final index = notes.indexWhere((note) => note['id'] == id);
        if (index < 0) {
          notes.add(draft);
        } else {
          notes[index] = draft;
        }
        await _persist();
        return draft;
      case 'reader_delete_note':
        _notes[_reader(request).hash]?.removeWhere(
          (note) => note['id'] == request['note_id'],
        );
        await _persist();
        return null;
      case 'auth_login':
        return _signIn(request);
      case 'auth_register':
        return {'status': 'signed_in', ..._signIn(request)};
      case 'auth_current_session':
        return _session;
      case 'auth_refresh':
        final session = _session;
        if (session == null) {
          throw const MoyueSdkException('not_authenticated', '请先登录');
        }
        return _session = {
          ...session,
          'expires_at_ms': _clock()
              .add(const Duration(hours: 1))
              .millisecondsSinceEpoch,
        };
      case 'auth_logout':
        _session = null;
        return null;
      case 'pair_start':
        _expires = _clock().add(const Duration(minutes: 5));
        _pairedSession = null;
        return _pair = {
          'pair_code': _randomString(8),
          'poll_token': _randomString(24),
          'expires_in': 300,
        };
      case 'pair_confirm':
        if (_pairExpired || _pairedSession != null) {
          throw const MoyueSdkException('invalid', '配对码已失效，请重新生成');
        }
        if (request['pair_code'] != _pair?['pair_code']) {
          throw const MoyueSdkException('invalid', '配对码不匹配');
        }
        // The offline adapter can pair without a signed-in demo account; the
        // native SDK still requires one and AppState checks it first.
        _pairedSession =
            _session ??
            {
              'user_id': 'demo-kindle',
              'email': 'kindle@moyue.demo',
              'expires_at_ms': _clock()
                  .add(const Duration(hours: 1))
                  .millisecondsSinceEpoch,
            };
        return null;
      case 'pair_poll':
        if (_pairExpired || request['poll_token'] != _pair?['poll_token']) {
          return {'status': 'expired'};
        }
        return _pairedSession != null
            ? {'status': 'signed_in', ...?_pairedSession}
            : {'status': 'pending'};
      case 'storage_quota':
        return {'usage': 31_457_280, 'quota': 104_857_600};
      case 'sync_now':
        return {
          'books': _books.length,
          'configs': _books.values
              .where((book) => book['current_page'] != null)
              .length,
          'notes': _notes.values.fold(
            0,
            (count, notes) => count + notes.length,
          ),
          'stat_pages': 0,
        };
      default:
        throw const MoyueSdkException('unavailable', '此操作需要原生 SDK');
    }
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) async {
    final reader = _readers.values.firstWhere((reader) => reader.hash == path);
    return reader.frame(page);
  }

  @override
  Future<void> dispose() async => _readers.clear();
}
