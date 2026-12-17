import 'dart:async';

import 'package:flutter/foundation.dart';

import 'models.dart';
import 'reader_tools.dart';
import 'tts_bridge.dart';

typedef TtsPage = ({String book, ReaderFrame frame, int? chapterEnd});

enum TtsSleep {
  off('关闭'),
  minutes15('15 分钟', Duration(minutes: 15)),
  minutes30('30 分钟', Duration(minutes: 30)),
  minutes60('60 分钟', Duration(minutes: 60)),
  chapterEnd('本章结束');

  const TtsSleep(this.label, [this.duration]);
  final String label;
  final Duration? duration;
}

/// Keeps system speech, sentence selection and reader navigation in one session.
class TtsController extends ChangeNotifier {
  TtsController({
    required this.bridge,
    required this.currentPage,
    required this.advancePage,
  }) {
    _subscription = bridge.events.listen(_onEvent);
  }

  static const rates = <double>[.5, .75, 1, 1.25, 1.5, 2];
  final TtsBridge bridge;
  final TtsPage? Function() currentPage;
  final Future<TtsPage?> Function(TtsPage page, bool Function() isCurrent)
  advancePage;
  late final StreamSubscription<TtsEvent> _subscription;

  TtsPage? _page;
  int _session = 0;
  Future<void>? _voiceLoad;
  int _nextId = 0;
  int? _utterance;
  bool _advancing = false;
  bool _disposed = false;
  List<ReaderSentence> _sentences = const [];
  Timer? _timer;
  int? _chapterEnd;

  List<TtsVoice> voices = const [];
  TtsSleep sleep = TtsSleep.off;
  double rate = 1;
  String? voiceId;
  String? error;
  int index = 0;
  int offset = 0;
  int length = 0;
  bool paused = false;

  bool get active => _page != null;
  bool get playing => active && !paused;
  bool get isSilent => bridge.isSilent;
  bool get canPrevious => active && index > 0;
  bool get canNext =>
      active && !_advancing && (!paused || index + 1 < _sentences.length);
  ReaderSentence? get sentence => _sentences.elementAtOrNull(index);
  ReaderPosition? get position => _page?.frame.position;

  Future<void> loadVoices() => _voiceLoad ??= _loadVoices();

  Future<void> _loadVoices() async {
    try {
      voices = await bridge.listVoices();
    } catch (_) {
      voices = const [];
    } finally {
      _voiceLoad = null;
    }
    _notify();
  }

  Future<void> toggle() => playing ? pause() : play();

  Future<void> play() async {
    if (_disposed || playing) return;
    if (active) {
      final current = currentPage();
      if (current != null && current.frame.position.page != position?.page) {
        _load(current);
      }
      paused = false;
      _notify();
      if (_advancing) return;
      if (_utterance == null) {
        await _speakCurrent();
      } else {
        await _control(bridge.resume);
      }
      return;
    }
    final page = currentPage();
    if (page == null) return;
    error = null;
    _load(page);
    _chapterEnd = page.chapterEnd;
    if (_sentences.isEmpty) {
      _page = null;
      error = '本页没有可朗读的正文';
      _notify();
      return;
    }
    _scheduleSleep();
    unawaited(loadVoices());
    await _speakCurrent();
  }

  void _load(TtsPage page) {
    _page = page;
    index = 0;
    _sentences = splitReaderSentences(readerPageText(page.frame));
  }

  Future<void> pause() async {
    if (!playing) return;
    ++_session;
    paused = true;
    _advancing = false;
    _notify();
    if (_utterance != null) await _control(bridge.pause);
  }

  Future<void> previous() async {
    if (canPrevious) await _playAt(index - 1);
  }

  Future<void> next() async {
    if (!canNext) return;
    if (index + 1 < _sentences.length) {
      await _playAt(index + 1);
    } else {
      final session = _session;
      final revision = ++_nextId;
      _utterance = null;
      await _control(bridge.stop);
      if (playing && session == _session && revision == _nextId) {
        await _advance(session);
      }
    }
  }

  Future<void> _playAt(int target) async {
    final session = _session;
    index = target;
    final revision = ++_nextId;
    _utterance = null;
    offset = length = 0;
    _notify();
    await _control(bridge.stop);
    if (session == _session && revision == _nextId) await _speakCurrent();
  }

  Future<void> setRate(double value) async {
    if (!rates.contains(value) || rate == value) return;
    rate = value;
    _notify();
    if (active && !_advancing) await _playAt(index);
  }

  Future<void> setVoice(String? value) async {
    if (voiceId == value) return;
    voiceId = value;
    _notify();
    if (active && !_advancing) await _playAt(index);
  }

  void setSleep(TtsSleep value) {
    sleep = value;
    if (value == TtsSleep.chapterEnd) {
      _chapterEnd = currentPage()?.chapterEnd;
    }
    _scheduleSleep();
    _notify();
  }

  void _scheduleSleep() {
    _timer?.cancel();
    final duration = sleep.duration;
    _timer = active && duration != null ? Timer(duration, stop) : null;
  }

  /// Reconciles external navigation with the speaking page.
  void pageChanged() {
    if (_advancing || !active) return;
    final current = currentPage();
    if (current?.book != _page?.book ||
        current?.frame.position.page != position?.page ||
        current?.frame.position.xpointer != position?.xpointer) {
      unawaited(stop());
    }
  }

  Future<void> _speakCurrent() async {
    final line = sentence;
    if (!active || paused || line == null) return;
    offset = length = 0;
    final id = ++_nextId;
    _utterance = id;
    _notify();
    try {
      await bridge.speak(id, line.text, voiceId, rate);
    } catch (_) {
      if (_utterance == id) await _fail();
    }
    _notify();
  }

  Future<void> _control(Future<void> Function() action) async {
    final session = _session;
    try {
      await action();
    } catch (_) {
      if (session == _session && active) await _fail();
    }
  }

  void _onEvent(TtsEvent event) {
    if (event.id != _utterance || !active) return;
    switch (event.kind) {
      case TtsEventKind.progress:
        offset = event.offset;
        length = event.length;
      case TtsEventKind.finish:
        _utterance = null;
        if (index + 1 < _sentences.length) {
          index++;
          offset = length = 0;
          _notify();
          unawaited(_speakCurrent());
        } else if (playing) {
          unawaited(_advance(_session));
        }
      case TtsEventKind.cancel:
        unawaited(stop());
      case TtsEventKind.error:
        unawaited(_fail());
    }
  }

  Future<void> _advance(int session) async {
    bool isCurrent() => playing && session == _session;
    if (_advancing || !isCurrent()) return;
    _advancing = true;
    _notify();
    try {
      while (isCurrent()) {
        final page = _page!;
        final next = page.frame.position.page + 1;
        if (next >= page.frame.position.pageCount ||
            (sleep == TtsSleep.chapterEnd &&
                next >= (_chapterEnd ?? page.frame.position.pageCount))) {
          break;
        }
        final following = await advancePage(page, isCurrent);
        if (!isCurrent()) return;
        if (following == null ||
            following.book != page.book ||
            following.frame.position.page != next) {
          break;
        }
        _load(following);
        if (_sentences.isNotEmpty) {
          _advancing = false;
          _notify();
          await _speakCurrent();
          return;
        }
      }
      if (isCurrent()) await stop();
    } catch (_) {
      if (isCurrent()) await _fail();
    }
  }

  Future<void> _fail() {
    error = '系统朗读暂时不可用';
    return stop();
  }

  Future<void> stop() async {
    final shouldStop = active || _utterance != null;
    ++_session;
    _page = null;
    _sentences = const [];
    _utterance = null;
    _advancing = paused = false;
    index = offset = length = 0;
    _timer?.cancel();
    _timer = null;
    if (shouldStop) {
      final stopping = _control(bridge.stop);
      _notify();
      await stopping;
    }
  }

  void dismiss() {
    final hadError = error != null;
    error = null;
    unawaited(stop());
    if (hadError) _notify();
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  @override
  void dispose() {
    _disposed = true;
    unawaited(_subscription.cancel());
    unawaited(stop().whenComplete(bridge.dispose));
    super.dispose();
  }
}
