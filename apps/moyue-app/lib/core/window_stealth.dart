import 'package:flutter/services.dart';

/// Native window sizes offered by the stealth adjustment panel.
enum StealthWindowSize {
  small('小窗'),
  medium('中窗'),
  wide('宽条');

  const StealthWindowSize(this.label);

  final String label;
}

/// Native window effects. Unregistered platforms keep the Flutter reader usable.
class WindowStealth {
  const WindowStealth();

  static const _channel = MethodChannel('moyue/window_stealth');

  static const dragLeft = 6.0;
  static const dragTop = 6.0;
  static const dragRight = 62.0;
  static const dragHeight = 40.0;

  /// Applies the window appearance or restores its original configuration.
  Future<bool> setStealthMode({
    required bool enabled,
    required bool adjusting,
    required bool alwaysOnTop,
  }) => _invoke('setStealthMode', {
    'enabled': enabled,
    'adjusting': adjusting,
    'alwaysOnTop': alwaysOnTop,
    if (adjusting)
      'dragBar': {
        'left': dragLeft,
        'top': dragTop,
        'right': dragRight,
        'height': dragHeight,
      },
  });

  /// Fits the selected preset onto the current screen.
  Future<bool> resize(StealthWindowSize size) => _invoke('resize', size.name);

  /// Minimizes the window when the native runner supports it.
  Future<bool> bossHide() => _invoke('bossHide');

  /// Restores the window and returns focus to the reader.
  Future<bool> bossRestore() => _invoke('bossRestore');

  /// Receives a restore initiated from the macOS Dock.
  void onRestored(void Function()? callback) {
    _channel.setMethodCallHandler(
      callback == null
          ? null
          : (call) async {
              if (call.method == 'bossRestored') callback();
            },
    );
  }

  Future<bool> _invoke(String method, [Object? arguments]) async {
    try {
      await _channel.invokeMethod<void>(method, arguments);
      return true;
    } on MissingPluginException {
      return false;
    }
  }
}
