import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:moyue_app/app.dart';
import 'package:moyue_app/core/ai_companion.dart';
import 'package:moyue_app/core/memory_sdk.dart';
import 'package:moyue_app/core/models.dart';
import 'package:moyue_app/core/reader_tools.dart';
import 'package:moyue_app/core/tts_bridge.dart';
import 'package:moyue_app/core/tts_controller.dart';
import 'package:moyue_app/state/app_state.dart';

Finder _key(String value) => find.byKey(ValueKey(value));

class _Speech implements TtsBridge {
  final _stream = StreamController<TtsEvent>.broadcast();
  final utterances = <({int id, String text, double rate, String? voice})>[];
  int stops = 0;
  int pauses = 0;
  int resumes = 0;

  @override
  Stream<TtsEvent> get events => _stream.stream;

  @override
  bool get isSilent => false;

  @override
  Future<List<TtsVoice>> listVoices() async => [
    (id: 'mandarin', name: '普通话', locale: 'zh-CN'),
  ];

  @override
  Future<void> speak(int id, String text, String? voiceId, double rate) async {
    utterances.add((id: id, text: text, rate: rate, voice: voiceId));
  }

  void event(TtsEventKind kind, {int? id, int offset = 0, int length = 0}) {
    _stream.add((
      id: id ?? utterances.last.id,
      kind: kind,
      offset: offset,
      length: length,
    ));
  }

  @override
  Future<void> pause() async => pauses++;

  @override
  Future<void> resume() async => resumes++;

  @override
  Future<void> stop() async => stops++;

  @override
  void dispose() => unawaited(_stream.close());
}

class _ReaderFixture extends MemorySdk {
  _ReaderFixture({this.chapters});

  final List<ReaderTocEntry>? chapters;
  final previewStarted = Completer<void>();
  Completer<void>? releasePreview;
  int locationWrites = 0;
  String? _anchor;

  @override
  Future<Object?> call(String method, [Json request = const {}]) async {
    final toc = chapters;
    if (method == 'reader_toc' && toc != null) {
      return [
        for (final entry in toc)
          {
            'title': entry.title,
            'page': entry.page,
            if (entry.level != 0) 'level': entry.level,
            'xpointer': entry.xpointer,
          },
      ];
    }
    if (method == 'reader_goto_xpointer') {
      locationWrites++;
      _anchor = request['xpointer'] as String;
    }
    if (method == 'reader_render_page') {
      if (request['page'] != null) {
        locationWrites++;
        _anchor = null;
      }
      final frame = await super.call(method, request) as Json;
      return {...frame, if (_anchor != null) 'xpointer': _anchor};
    }
    return super.call(method, request);
  }

  @override
  Future<Json> previewPage(String path, Json style, int page) async {
    if (releasePreview case final gate?) {
      if (!previewStarted.isCompleted) previewStarted.complete();
      await gate.future;
    }
    return super.previewPage(path, style, page);
  }
}

class _HttpHeaders implements HttpHeaders {
  final values = <String, Object>{};

  @override
  set contentType(ContentType? value) => values['content-type'] = value!;

  @override
  void set(String name, Object value, {bool preserveHeaderCase = false}) {
    values[name] = value;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _HttpResponse extends Stream<List<int>> implements HttpClientResponse {
  _HttpResponse(this.statusCode, this.body);

  @override
  final int statusCode;
  final String body;

  @override
  StreamSubscription<List<int>> listen(
    void Function(List<int>)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) => Stream<List<int>>.value(utf8.encode(body)).listen(
    onData,
    onError: onError,
    onDone: onDone,
    cancelOnError: cancelOnError,
  );

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _HttpRequest implements HttpClientRequest {
  final body = StringBuffer();
  final response = Completer<HttpClientResponse>();

  @override
  final _HttpHeaders headers = _HttpHeaders();

  @override
  bool followRedirects = true;

  @override
  void write(Object? object) => body.write(object);

  @override
  Future<HttpClientResponse> close() => response.future;

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Client implements HttpClient {
  final request = _HttpRequest();
  Uri? url;
  bool closed = false;

  @override
  Duration? connectionTimeout;

  @override
  Future<HttpClientRequest> postUrl(Uri uri) async {
    url = uri;
    return request;
  }

  @override
  void close({bool force = false}) {
    closed = force;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

const _localContext = (
  book: 'fixture',
  chapter: '第一章',
  page: AiCitation(0, 'page:0', '窗边有一本书。走廊上的灯亮了。'),
  selection: AiCitation(0, 'page:0:8', '走廊上的灯亮了。'),
);

Future<AppState> _reader(
  WidgetTester tester,
  _Speech speech, {
  double? mobileWidth,
  MemorySdk? sdk,
}) async {
  debugDefaultTargetPlatformOverride = mobileWidth == null
      ? TargetPlatform.macOS
      : TargetPlatform.iOS;
  tester.view
    ..physicalSize = Size(mobileWidth ?? 1360, 820)
    ..devicePixelRatio = 1;
  const stealth = MethodChannel('moyue/window_stealth');
  final messenger = tester.binding.defaultBinaryMessenger;
  messenger.setMockMethodCallHandler(stealth, (_) async => null);
  addTearDown(() => messenger.setMockMethodCallHandler(stealth, null));
  final state = AppState(sdk ?? MemorySdk(), ttsBridge: speech);
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    state.dispose();
    tester.view
      ..resetPhysicalSize()
      ..resetDevicePixelRatio();
    debugDefaultTargetPlatformOverride = null;
  });
  await tester.pumpWidget(MoyueApp(state: state));
  await tester.pumpAndSettle();
  await state.openBook(state.books.first);
  await tester.pumpAndSettle();
  return state;
}

Future<void> _tap(WidgetTester tester, Finder finder) async {
  await tester.tap(finder);
  await tester.pumpAndSettle();
}

Future<void> _finishPage(
  WidgetTester tester,
  AppState state,
  _Speech speech,
) async {
  final page = state.position!.page;
  final count = splitReaderSentences(readerPageText(state.frame!)).length;
  for (var index = state.tts.index; index < count; index++) {
    expect(state.position!.page, page);
    speech.event(TtsEventKind.finish);
    await tester.pumpAndSettle();
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('mixed punctuation, UTF-16 offsets and native word reconstruction', () {
    const text = '  中文。 Hello!?\r\n🌙 正好； Again; Fin.';
    final lines = splitReaderSentences(text);
    expect(lines.map((line) => line.text), [
      '中文。',
      'Hello!?',
      '🌙 正好；',
      'Again;',
      'Fin.',
    ]);
    for (final line in lines) {
      expect(
        text.substring(line.offset, line.offset + line.text.length),
        line.text,
      );
    }
    expect(splitReaderSentences('。！？\n   '), isEmpty);
    const frame = ReaderFrame(
      position: ReaderPosition(0, 1, 'page:0', 0),
      words: [
        ReaderWord('晨', '/p[1]/text().0', '/p[1]/text().1', [], null, null),
        ReaderWord('光。', '/p[1]/text().1', '/p[1]/text().3', [], null, null),
        ReaderWord(
          'Hello!',
          '/p[2]/text().0',
          '/p[2]/text().6',
          [],
          null,
          null,
        ),
      ],
    );
    expect(readerPageText(frame), '晨光。\nHello!');
    expect(splitReaderSentences(readerPageText(frame)).length, 2);
  });

  test('missing native channel plays a labelled silent preview', () async {
    const channel = MethodChannel('test/moyue/tts/missing');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMessageHandler(channel.name, (_) async => null);
    addTearDown(() => messenger.setMockMessageHandler(channel.name, null));
    final bridge = MethodChannelTtsBridge(channel: channel);
    final events = <TtsEvent>[];
    final subscription = bridge.events.listen(events.add);
    expect(await bridge.listVoices(), isEmpty);
    expect(bridge.isSilent, isTrue);
    await bridge.speak(1, '短句。', null, 2);
    await bridge.pause();
    await Future<void>.delayed(const Duration(milliseconds: 500));
    expect(events, isEmpty);
    await bridge.resume();
    await Future<void>.delayed(const Duration(milliseconds: 500));
    expect(events.single.kind, TtsEventKind.finish);
    expect(events.single.id, 1);
    await subscription.cancel();
    bridge.dispose();
  });

  test(
    'system channel carries identifiers, rates and range callbacks',
    () async {
      const channel = MethodChannel('test/moyue/tts/native');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      final calls = <MethodCall>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        calls.add(call);
        return call.method == 'listVoices'
            ? [
                {'id': 'system-zh', 'name': '普通话', 'locale': 'zh-CN'},
              ]
            : null;
      });
      addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
      final bridge = MethodChannelTtsBridge(channel: channel);
      final events = <TtsEvent>[];
      final subscription = bridge.events.listen(events.add);
      expect((await bridge.listVoices()).single.locale, 'zh-CN');
      for (final (index, rate) in TtsController.rates.indexed) {
        await bridge.speak(index, '双语。EN.', 'system-zh', rate);
        expect(calls.last.arguments, {
          'utteranceId': index,
          'text': '双语。EN.',
          'voiceId': 'system-zh',
          'rate': rate,
        });
      }
      await bridge.pause();
      await bridge.resume();
      await bridge.stop();
      expect(calls.skip(calls.length - 3).map((call) => call.method), [
        'pause',
        'resume',
        'stop',
      ]);
      for (final method in ['onProgress', 'onFinish', 'onCancel', 'onError']) {
        await messenger.handlePlatformMessage(
          channel.name,
          channel.codec.encodeMethodCall(
            MethodCall(method, {'utteranceId': 7, 'offset': 1, 'length': 2}),
          ),
          (_) {},
        );
      }
      await Future<void>.delayed(Duration.zero);
      expect(events.map((event) => event.kind), TtsEventKind.values);
      expect(events.first, (
        id: 7,
        kind: TtsEventKind.progress,
        offset: 1,
        length: 2,
      ));
      await subscription.cancel();
      bridge.dispose();
    },
  );

  testWidgets(
    'desktop float, shortcuts, voice, speed, sentence navigation and end of book',
    (tester) async {
      final speech = _Speech();
      final state = await _reader(tester, speech);
      await state.goToPage(1);
      await tester.pumpAndSettle();
      await _tap(tester, _key('desktop-tts-toggle'));
      expect(_key('desktop-tts-float'), findsOneWidget);
      expect(speech.utterances.last.rate, 1);
      await _tap(tester, _key('tts-next'));
      expect(state.tts.index, 1);
      await _tap(tester, _key('tts-previous'));
      expect(state.tts.index, 0);
      await _tap(tester, _key('tts-rate'));
      await _tap(tester, find.text('1.5x').last);
      expect(speech.utterances.last.rate, 1.5);
      await _tap(tester, _key('tts-voice'));
      await _tap(tester, find.text('普通话 · zh-CN'));
      expect(speech.utterances.last.voice, 'mandarin');
      await _tap(tester, _key('tts-play'));
      expect(state.tts.paused, isTrue);
      expect(speech.pauses, 1);
      await _tap(tester, _key('tts-play'));
      expect(speech.resumes, 1);
      await _finishPage(tester, state, speech);
      expect(state.position!.page, 2);
      expect(state.tts.index, 0);

      await state.setStealthEnabled(true);
      await tester.pumpAndSettle();
      expect(_key('desktop-tts-float').hitTestable(), findsOneWidget);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyT);
      await tester.pumpAndSettle();
      expect(state.tts.active, isFalse);
      await state.setStealthEnabled(false);
      await state.goToPage(state.position!.pageCount - 1);
      await tester.pumpAndSettle();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyP);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
      await _tap(tester, find.text('系统朗读'));
      final last = state.position!.page;
      await _finishPage(tester, state, speech);
      expect(state.position!.page, last);
      expect(state.tts.active, isFalse);
      expect(_key('desktop-tts-float'), findsNothing);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'chapter and minute sleep stop, switching and leaving ignore stale events',
    (tester) async {
      final speech = _Speech();
      final state = await _reader(tester, speech);
      await state.goToPage(2);
      state.tts.setSleep(TtsSleep.chapterEnd);
      await state.tts.play();
      await tester.pumpAndSettle();
      await _finishPage(tester, state, speech);
      expect(state.position!.page, 2);
      expect(state.tts.active, isFalse);

      for (final sleep in [
        TtsSleep.minutes15,
        TtsSleep.minutes30,
        TtsSleep.minutes60,
      ]) {
        state.tts.setSleep(sleep);
        await state.tts.play();
        await tester.pump(sleep.duration! - const Duration(seconds: 1));
        expect(state.tts.active, isTrue);
        await tester.pump(const Duration(seconds: 1));
        expect(state.tts.active, isFalse);
      }

      await state.tts.play();
      final old = speech.utterances.last.id;
      await state.openBook(state.books[1]);
      await tester.pumpAndSettle();
      expect(state.tts.active, isFalse);
      await state.tts.play();
      final count = speech.utterances.length;
      speech.event(TtsEventKind.finish, id: old);
      await tester.pump();
      expect(speech.utterances.length, count);
      state.navigate(AppSection.library);
      await tester.pumpAndSettle();
      expect(state.tts.active, isFalse);
      await tester.pump(const Duration(hours: 1));
      expect(speech.utterances.length, count);
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets('a finish queued before pause cannot turn the page', (
    tester,
  ) async {
    final speech = _Speech();
    final sdk = _ReaderFixture();
    final state = await _reader(tester, speech, sdk: sdk);
    final page = state.position!.page;
    await state.tts.play();
    final count = splitReaderSentences(readerPageText(state.frame!)).length;
    for (var index = 1; index < count; index++) {
      await state.tts.next();
    }
    speech.event(TtsEventKind.finish);
    await state.tts.pause();
    await tester.pumpAndSettle();
    expect(state.tts.paused, isTrue);
    expect(state.position!.page, page);
    expect(sdk.locationWrites, 0);

    await state.tts.play();
    await _finishPage(tester, state, speech);
    expect(state.position!.page, page + 1);
    expect(sdk.locationWrites, 1);
  });

  for (final interruption in ['pause and resume', 'stop', 'sleep timer']) {
    testWidgets('$interruption invalidates an in-flight TTS page preview', (
      tester,
    ) async {
      final speech = _Speech();
      final sdk = _ReaderFixture();
      final state = await _reader(tester, speech, sdk: sdk);
      final before = state.position!;
      final booksBefore = await sdk.call('library_list');
      final preview = sdk.releasePreview = Completer<void>();
      if (interruption == 'sleep timer') {
        state.tts.setSleep(TtsSleep.minutes15);
      }
      await state.tts.play();
      await _finishPage(tester, state, speech);
      expect(sdk.previewStarted.isCompleted, isTrue);
      expect(state.position, same(before));

      switch (interruption) {
        case 'pause and resume':
          await state.tts.pause();
          await state.tts.play();
        case 'stop':
          await state.tts.stop();
        case 'sleep timer':
          await tester.pump(TtsSleep.minutes15.duration!);
      }
      preview.complete();
      await tester.pumpAndSettle();
      expect(state.tts.playing, interruption == 'pause and resume');
      expect(state.position, same(before));
      expect(sdk.locationWrites, 0);
      expect(await sdk.call('library_list'), booksBefore);
    });
  }

  testWidgets('chapter sleep crosses child sections but stops before a peer', (
    tester,
  ) async {
    final speech = _Speech();
    final sdk = _ReaderFixture(
      chapters: const [
        ReaderTocEntry('第一章', 0, 0, 'page:0'),
        ReaderTocEntry('开篇小节', 0, 1, 'page:0:1'),
        ReaderTocEntry('第二小节', 1, 1, 'page:1'),
        ReaderTocEntry('第三小节', 2, 1, 'page:2'),
        ReaderTocEntry('第二章', 3, 0, 'page:3'),
      ],
    );
    final state = await _reader(tester, speech, sdk: sdk);
    await state.goToPage(0);
    state.tts.setSleep(TtsSleep.chapterEnd);
    await state.tts.play();
    for (final next in [1, 2]) {
      await _finishPage(tester, state, speech);
      expect(state.position!.page, next);
      expect(state.tts.playing, isTrue);
    }
    await _finishPage(tester, state, speech);
    expect(state.position!.page, 2);
    expect(state.tts.active, isFalse);
  });

  testWidgets('chapter sleep respects an adjacent heading on the same page', (
    tester,
  ) async {
    final speech = _Speech();
    final sdk = _ReaderFixture(
      chapters: const [
        ReaderTocEntry('第一章', 0, 0, 'page:0'),
        ReaderTocEntry('第二章', 1, 0, 'page:1'),
        ReaderTocEntry('第三章', 1, 0, 'page:1:1'),
        ReaderTocEntry('第四章', 3, 0, 'page:3'),
      ],
    );
    final state = await _reader(tester, speech, sdk: sdk);
    await state.goToPage(1);
    state.tts.setSleep(TtsSleep.chapterEnd);
    await state.tts.play();
    expect(state.tts.playing, isTrue);
    await _finishPage(tester, state, speech);
    expect(state.position!.page, 1);
    expect(state.tts.active, isFalse);

    await state.goToChapter(state.toc[2]);
    await state.tts.play();
    await _finishPage(tester, state, speech);
    expect(state.position!.page, 2);
    expect(state.tts.playing, isTrue);
    await _finishPage(tester, state, speech);
    expect(state.position!.page, 2);
    expect(state.tts.active, isFalse);
  });

  test('BYOK permits HTTPS and HTTP loopback addresses only', () {
    Uri? endpoint(String url) => AiConfig(baseUrl: url, model: 'test').endpoint;
    expect(endpoint('http://example.com'), isNull);
    expect(endpoint('http://localhost.example.com'), isNull);
    for (final url in [
      'http://localhost',
      'http://127.0.0.1:11434',
      'http://[::1]',
      'https://api.example.com',
    ]) {
      expect(endpoint(url), Uri.parse('$url/v1/chat/completions'));
    }
  });

  for (final interruption in ['revocation', 'clear', 'book switch']) {
    test('search failure after $interruption is discarded', () async {
      var book = _localContext.book;
      final ai = AiCompanion(currentBook: () => book);
      addTearDown(ai.dispose);
      await ai.setAuthorized(true);
      final failure = Completer<List<ReaderSearchResult>>();
      var searches = 0;
      final pending = ai.ask(
        AiAction.question,
        _localContext,
        question: 'light',
        search: (_, _) {
          searches++;
          return failure.future;
        },
      );
      expect(searches, 1);
      switch (interruption) {
        case 'revocation':
          await ai.setAuthorized(false);
        case 'clear':
          ai.clearHistory();
        case 'book switch':
          book = 'another-book';
      }
      failure.completeError(StateError('Search failed'));
      expect(await pending, isNull);
      expect(ai.historyFor(_localContext.book), isEmpty);
      expect(ai.busyFor(_localContext.book), isFalse);
    });
  }

  test(
    'BYOK defaults off and sends only the chosen excerpt and question',
    () async {
      final client = _Client();
      final ai = AiCompanion(clientFactory: () => client);
      addTearDown(ai.dispose);
      await ai.saveConfig(
        const AiConfig(
          baseUrl: 'https://example.invalid/v1/',
          model: 'reader-model',
          apiKey: 'test-key',
        ),
      );
      Future<List<ReaderSearchResult>> search(
        String query,
        bool Function() current,
      ) => Future.value(const []);
      expect(
        await ai.ask(
          AiAction.question,
          _localContext,
          question: '谁开了灯？',
          search: search,
        ),
        isNull,
      );
      expect(client.url, isNull);
      await ai.setAuthorized(true);
      final pending = ai.ask(
        AiAction.question,
        _localContext,
        question: '谁开了灯？',
        search: search,
      );
      await Future<void>.delayed(Duration.zero);
      expect(
        client.url.toString(),
        'https://example.invalid/v1/chat/completions',
      );
      expect(client.request.followRedirects, isFalse);
      expect(client.request.headers.values['authorization'], 'Bearer test-key');
      final payload = jsonDecode(client.request.body.toString()) as Json;
      expect(payload['model'], 'reader-model');
      final messages = (payload['messages'] as List).cast<Json>();
      expect(messages.last['content'], contains('走廊上的灯亮了。'));
      expect(messages.last['content'], contains('谁开了灯？'));
      expect(client.request.body.toString(), isNot(contains('窗边有一本书。')));
      expect(client.request.body.toString(), isNot(contains('page:0')));
      client.request.response.complete(
        _HttpResponse(200, '{"choices":[{"message":{"content":"摘录没有说明。"}}]}'),
      );
      final answer = await pending;
      expect(answer?.text, '摘录没有说明。');
      expect(answer?.offline, isFalse);
      expect(client.closed, isTrue);
      expect(ai.historyFor('other-book'), isEmpty);
    },
  );

  test(
    'HTTP failure falls back, real response arriving after revocation is discarded',
    () async {
      var client = _Client();
      final ai = AiCompanion(clientFactory: () => client);
      addTearDown(ai.dispose);
      await ai.setAuthorized(true);
      await ai.saveConfig(
        const AiConfig(baseUrl: 'https://example.invalid', model: 'test'),
      );
      Future<List<ReaderSearchResult>> search(
        String query,
        bool Function() current,
      ) => Future.value(const []);
      client.request.response.complete(_HttpResponse(503, 'Unavailable'));
      final degraded = await ai.ask(
        AiAction.summary,
        _localContext,
        search: search,
      );
      expect(degraded?.offline, isTrue);
      expect(degraded?.requestFailed, isTrue);
      expect(degraded?.citations.single.anchor, 'page:0');
      client = _Client();
      final pending = ai.ask(AiAction.explain, _localContext, search: search);
      await Future<void>.delayed(Duration.zero);
      await ai.setAuthorized(false);
      ai.clearHistory();
      expect(client.closed, isTrue);
      client.request.response.complete(
        _HttpResponse(200, '{"choices":[{"message":{"content":"迟到的回答"}}]}'),
      );
      expect(await pending, isNull);
      expect(ai.historyFor('fixture'), isEmpty);
    },
  );

  test(
    'BYOK settings and opt-in persist, clearing removes the stored key',
    () async {
      final folder = await Directory.systemTemp.createTemp('moyue-ai-test-');
      final file = File('${folder.path}/ai-companion.json');
      final first = AiCompanion(settingsFile: file);
      final second = AiCompanion(settingsFile: file);
      addTearDown(() async {
        first.dispose();
        second.dispose();
        await folder.delete(recursive: true);
      });
      await first.saveConfig(
        const AiConfig(
          baseUrl: 'http://localhost:9000/custom',
          apiKey: 'fixture-only',
          model: 'local',
        ),
      );
      await first.setAuthorized(true);
      await second.load();
      expect(second.authorized, isTrue);
      expect(second.config.endpoint?.path, '/custom/chat/completions');
      expect(second.config.apiKey, 'fixture-only');
      await second.setAuthorized(false);
      await second.clearConfig();
      await first.load();
      expect(first.authorized, isFalse);
      expect(first.config.isEmpty, isTrue);
      expect(await file.readAsString(), isNot(contains('fixture-only')));
    },
  );

  testWidgets(
    'desktop companion opt-in, search citation jump, note, withdrawal and cache',
    (tester) async {
      final state = await _reader(tester, _Speech());
      await state.goToPage(0);
      await tester.pumpAndSettle();
      await _tap(tester, _key('assist-toggle'));
      await _tap(tester, _key('desktop-ai-tab'));
      expect(_key('ai-action-summary'), findsNothing);
      await _tap(tester, _key('ai-authorize'));
      expect(find.text('离线本地伴读模式'), findsWidgets);
      await _tap(tester, _key('ai-action-related'));
      final book = state.activeBook!.hash;
      final answer = state.aiCompanion.historyFor(book).single;
      expect(answer.offline, isTrue);
      expect(answer.citations.length, greaterThan(1));
      final citation = answer.citations[1];
      expect(citation.page, isNot(state.position!.page));
      expect(citation.excerpt, isNotEmpty);
      await tester.scrollUntilVisible(
        _key('ai-citation-0-1'),
        160,
        scrollable: find
            .descendant(
              of: _key('ai-companion-panel'),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await _tap(tester, _key('ai-citation-0-1'));
      expect(state.position!.page, citation.page);
      await tester.scrollUntilVisible(
        _key('ai-save-note-0'),
        180,
        scrollable: find
            .descendant(
              of: _key('ai-companion-panel'),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await _tap(tester, _key('ai-save-note-0'));
      expect(state.notes.single.note, answer.text);
      expect(state.notes.single.xpointer0, answer.source.anchor);
      await tester.scrollUntilVisible(
        _key('ai-revoke'),
        -200,
        scrollable: find
            .descendant(
              of: _key('ai-companion-panel'),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await _tap(tester, _key('ai-revoke'));
      expect(state.aiCompanion.authorized, isFalse);
      expect(_key('ai-action-related'), findsNothing);
      await _tap(tester, _key('ai-clear-history'));
      expect(state.aiCompanion.historyFor(book), isEmpty);
      expect(tester.takeException(), isNull);
    },
  );

  for (final width in [375.0, 390.0, 430.0]) {
    testWidgets(
      'mobile P3 panels fit and citations return at ${width.toInt()} px',
      (tester) async {
        final speech = _Speech();
        final state = await _reader(tester, speech, mobileWidth: width);
        await state.goToPage(0);
        await tester.pumpAndSettle();
        await _tap(tester, _key('mobile-reader-canvas'));
        await _tap(tester, _key('mobile-action-tts'));
        expect(_key('mobile-tts-panel'), findsOneWidget);
        expect(_key('tts-sleep').hitTestable(), findsOneWidget);
        await _tap(tester, _key('tts-play'));
        await _tap(tester, find.byTooltip('关闭面板'));
        expect(_key('mobile-tts-capsule'), findsOneWidget);
        await _tap(tester, _key('mobile-tts-capsule'));
        await _tap(tester, _key('tts-close'));
        expect(_key('mobile-tts-capsule'), findsNothing);

        await _tap(tester, _key('mobile-action-toc'));
        await _tap(tester, _key('mobile-ai-drawer'));
        await _tap(tester, _key('ai-authorize'));
        await _tap(tester, _key('ai-action-related'));
        final answer = state.aiCompanion
            .historyFor(state.activeBook!.hash)
            .single;
        final citation = answer.citations[1];
        await tester.scrollUntilVisible(
          _key('ai-citation-0-1'),
          140,
          scrollable: find
              .descendant(
                of: _key('ai-companion-panel'),
                matching: find.byType(Scrollable),
              )
              .first,
        );
        await _tap(tester, _key('ai-citation-0-1'));
        expect(state.position!.page, citation.page);
        expect(_key('ai-companion-panel'), findsNothing);

        await _tap(tester, _key('mobile-action-notes'));
        await _tap(tester, _key('mobile-tool-companion'));
        expect(_key('ai-action-explain').hitTestable(), findsOneWidget);
        await _tap(tester, _key('ai-action-explain'));
        expect(
          state.aiCompanion.historyFor(state.activeBook!.hash).last.prompt,
          '解释选段',
        );
        expect(tester.takeException(), isNull);
      },
    );
  }
}
