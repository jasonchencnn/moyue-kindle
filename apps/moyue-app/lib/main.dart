import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import 'app.dart';
import 'core/memory_sdk.dart';
import 'core/native_sdk.dart';
import 'core/sdk.dart';
import 'state/app_state.dart';

/// Finds the SDK at the configured path or in the platform's app bundle.
String? resolveNativeLibraryPath({
  String? configuredLibrary,
  String? operatingSystem,
  String? resolvedExecutable,
  bool Function(String path)? fileExists,
}) {
  final explicit = (configuredLibrary ?? '').trim();
  if (explicit.isNotEmpty) {
    return explicit;
  }

  final platform = operatingSystem ?? Platform.operatingSystem;
  if (platform == 'android') {
    return 'libmoyue_sdk_ffi.so';
  }

  final windows = platform == 'windows';
  final executable = Uri.file(
    resolvedExecutable ?? Platform.resolvedExecutable,
    windows: windows,
  );
  final candidates = switch (platform) {
    'windows' => ['moyue_sdk_ffi.dll'],
    'ios' => [
      'Frameworks/moyue_sdk_ffi.framework/moyue_sdk_ffi',
      'libmoyue_sdk_ffi.dylib',
    ],
    'macos' => [
      '../Frameworks/libmoyue_sdk_ffi.dylib',
      'libmoyue_sdk_ffi.dylib',
    ],
    _ => const <String>[],
  };
  final exists = fileExists ?? (path) => File(path).existsSync();
  for (final candidate in candidates) {
    final path = executable.resolve(candidate).toFilePath(windows: windows);
    if (exists(path)) {
      return path;
    }
  }

  return null;
}

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  const library = String.fromEnvironment('MOYUE_SDK_LIBRARY');
  const api = String.fromEnvironment(
    'MOYUE_API_BASE',
    defaultValue: 'https://me.chen-cn.top/api',
  );
  const auth = String.fromEnvironment(
    'MOYUE_AUTH_BASE',
    defaultValue: 'https://me.chen-cn.top',
  );
  const anonKey = String.fromEnvironment('MOYUE_ANON_KEY');
  const fontFiles = String.fromEnvironment('MOYUE_FONT_FILES');

  final resolvedLibrary = resolveNativeLibraryPath(configuredLibrary: library);

  MoyueSdk sdk = MemorySdk();
  String? notice;
  Directory? dataDirectory;
  try {
    final directory = await getApplicationSupportDirectory();
    dataDirectory = await directory.create(recursive: true);
    final base = '${directory.path}${Platform.pathSeparator}';
    if (resolvedLibrary != null) {
      try {
        sdk = await NativeSdk.open(
          libraryPath: resolvedLibrary,
          databasePath: '${base}moyue.sqlite3',
          apiBase: api,
          authBase: auth,
          anonKey: anonKey.isEmpty ? null : anonKey,
          fontFiles: fontFiles.isEmpty ? const [] : fontFiles.split('|'),
        );
      } catch (_) {
        notice = '原生 SDK 启动失败，已打开临时演示书库';
        try {
          sdk = await MemorySdk.openLocal(File('${base}moyue-demo.json'));
        } catch (_) {
          sdk = MemorySdk();
        }
      }
    } else {
      sdk = await MemorySdk.openLocal(File('${base}moyue-demo.json'));
    }
  } catch (_) {
    notice = resolvedLibrary == null
        ? '本地演示书库暂不可用，已打开临时书库'
        : '原生 SDK 启动失败，已打开临时演示书库';
  }
  runApp(
    MoyueApp(
      state: AppState(sdk, dataDirectory: dataDirectory),
      startupNotice: notice,
    ),
  );
}
