import 'dart:async';

import 'package:flutter/services.dart';

typedef TtsVoice = ({String id, String name, String locale});
typedef TtsEvent = ({int id, TtsEventKind kind, int offset, int length});

enum TtsEventKind { progress, finish, cancel, error }

/// Speech driver. Offsets reported by the driver use UTF-16 code units.
abstract class TtsBridge {
  Stream<TtsEvent> get events;
  bool get isSilent;
  Future<List<TtsVoice>> listVoices();
  Future<void> speak(int id, String text, String? voiceId, double rate);
  Future<void> pause();
  Future<void> resume();
  Future<void> stop();
  void dispose();
}

/// System speech, with a timed silent preview when no plugin is registered.
class MethodChannelTtsBridge implements TtsBridge {
  MethodChannelTtsBridge({
    MethodChannel channel = const MethodChannel('moyue/tts'),
  }) : _channel = channel {
    _channel.setMethodCallHandler(_onEvent);
    _preview.events.listen((event) {
      if (!_disposed) _events.add(event);
    });
  }

  final MethodChannel _channel;
  final _preview = SilentTtsBridge();
  final _events = StreamController<TtsEvent>.broadcast();
  bool _missing = false;
  bool _disposed = false;
  int _generation = 0;

  @override
  Stream<TtsEvent> get events => _events.stream;

  @override
  bool get isSilent => _missing;

  Future<Object?> _invoke(String method, [Object? args]) async {
    if (_missing || _disposed) return null;
    try {
      return await _channel.invokeMethod<Object?>(method, args);
    } on MissingPluginException {
      _missing = true;
      return null;
    }
  }

  Future<void> _onEvent(MethodCall call) async {
    final kind = switch (call.method) {
      'onProgress' => TtsEventKind.progress,
      'onFinish' => TtsEventKind.finish,
      'onCancel' => TtsEventKind.cancel,
      'onError' => TtsEventKind.error,
      _ => null,
    };
    final args = call.arguments;
    if (_disposed || kind == null || args is! Map) return;
    final id = args['utteranceId'];
    if (id is! int) return;
    _events.add((
      id: id,
      kind: kind,
      offset: args['offset'] as int? ?? 0,
      length: args['length'] as int? ?? 0,
    ));
  }

  @override
  Future<List<TtsVoice>> listVoices() async {
    final voices = await _invoke('listVoices') as List? ?? const [];
    return [
      for (final voice in voices.cast<Map>())
        (
          id: voice['id'] as String,
          name: voice['name'] as String,
          locale: voice['locale'] as String,
        ),
    ];
  }

  @override
  Future<void> speak(int id, String text, String? voiceId, double rate) async {
    final generation = ++_generation;
    await _invoke('speak', {
      'utteranceId': id,
      'text': text,
      'voiceId': voiceId,
      'rate': rate,
    });
    if (_missing && !_disposed && generation == _generation) {
      await _preview.speak(id, text, voiceId, rate);
    }
  }

  @override
  Future<void> pause() async {
    if (_missing) {
      await _preview.pause();
    } else {
      await _invoke('pause');
      if (_missing) await _preview.pause();
    }
  }

  @override
  Future<void> resume() async {
    if (_missing) {
      await _preview.resume();
    } else {
      await _invoke('resume');
      if (_missing) await _preview.resume();
    }
  }

  @override
  Future<void> stop() async {
    ++_generation;
    final stopping = _invoke('stop');
    await _preview.stop();
    await stopping;
  }

  @override
  void dispose() {
    _disposed = true;
    _channel.setMethodCallHandler(null);
    _preview.dispose();
    unawaited(_events.close());
  }
}

/// Simulates completion without emitting audio on preview platforms.
class SilentTtsBridge implements TtsBridge {
  final _events = StreamController<TtsEvent>.broadcast();
  Timer? _timer;
  int? _id;
  Duration _remaining = Duration.zero;
  final _elapsed = Stopwatch();

  @override
  Stream<TtsEvent> get events => _events.stream;

  @override
  bool get isSilent => true;

  @override
  Future<List<TtsVoice>> listVoices() async => const [];

  @override
  Future<void> speak(int id, String text, String? voiceId, double rate) async {
    _timer?.cancel();
    _id = id;
    _remaining = Duration(
      milliseconds: (text.runes.length * 135 / rate).round().clamp(350, 20000),
    );
    _schedule();
  }

  void _schedule() {
    _elapsed
      ..reset()
      ..start();
    _timer = Timer(_remaining, () {
      final id = _id!;
      _timer = null;
      _id = null;
      _elapsed.stop();
      _events.add((id: id, kind: TtsEventKind.finish, offset: 0, length: 0));
    });
  }

  @override
  Future<void> pause() async {
    if (_timer == null) return;
    _timer?.cancel();
    _timer = null;
    _elapsed.stop();
    _remaining -= _elapsed.elapsed;
  }

  @override
  Future<void> resume() async {
    if (_id != null && _timer == null) _schedule();
  }

  @override
  Future<void> stop() async {
    _timer?.cancel();
    _timer = null;
    _id = null;
    _elapsed.stop();
  }

  @override
  void dispose() {
    unawaited(stop());
    unawaited(_events.close());
  }
}
