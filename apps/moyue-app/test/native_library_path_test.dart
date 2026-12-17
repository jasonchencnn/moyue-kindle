import 'package:flutter_test/flutter_test.dart';
import 'package:moyue_app/main.dart';

void main() {
  test('an explicit path takes precedence over platform discovery', () {
    expect(
      resolveNativeLibraryPath(
        configuredLibrary: '  /custom/sdk  ',
        operatingSystem: 'android',
      ),
      '/custom/sdk',
    );
  });

  test('Android uses the packaged library name', () {
    expect(
      resolveNativeLibraryPath(operatingSystem: 'android'),
      'libmoyue_sdk_ffi.so',
    );
  });

  test('Windows finds the DLL beside the executable', () {
    const dll = r'C:\Program Files\墨阅\moyue_sdk_ffi.dll';
    String? resolve(bool available) => resolveNativeLibraryPath(
      operatingSystem: 'windows',
      resolvedExecutable: r'C:\Program Files\墨阅\moyue_app.exe',
      fileExists: (path) => available && path == dll,
    );

    expect(resolve(true), dll);
    expect(resolve(false), isNull);
  });

  test('iOS prefers the embedded framework and falls back to the dylib', () {
    const app = '/private/var/Bundle/墨阅.app';
    const framework = '$app/Frameworks/moyue_sdk_ffi.framework/moyue_sdk_ffi';
    const dylib = '$app/libmoyue_sdk_ffi.dylib';
    String? resolve(Set<String> files) => resolveNativeLibraryPath(
      operatingSystem: 'ios',
      resolvedExecutable: '$app/Runner',
      fileExists: files.contains,
    );

    expect(resolve({framework, dylib}), framework);
    expect(resolve({dylib}), dylib);
    expect(resolve({}), isNull);
  });

  test('macOS checks Contents/Frameworks before the executable directory', () {
    const contents = '/Applications/墨阅.app/Contents';
    const framework = '$contents/Frameworks/libmoyue_sdk_ffi.dylib';
    const dylib = '$contents/MacOS/libmoyue_sdk_ffi.dylib';
    String? resolve(Set<String> files) => resolveNativeLibraryPath(
      operatingSystem: 'macos',
      resolvedExecutable: '$contents/MacOS/moyue_app',
      fileExists: files.contains,
    );

    expect(resolve({framework, dylib}), framework);
    expect(resolve({dylib}), dylib);
    expect(resolve({}), isNull);
  });
}
