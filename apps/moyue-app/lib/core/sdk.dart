import 'models.dart';

/// The same JSON request contract is used by the native and offline adapters.
abstract interface class MoyueSdk {
  bool get isDemo;

  Future<Object?> call(String method, [Json request = const {}]);

  /// Reads the facing page without updating the stored reading location.
  Future<Json> previewPage(String path, Json style, int page);

  /// Releases native handles and temporary reader resources.
  Future<void> dispose();
}

/// An SDK error with a stable code and a UI-safe explanation.
class MoyueSdkException implements Exception {
  const MoyueSdkException(this.code, this.message, {this.status});

  final String code;
  final String message;
  final int? status;

  @override
  String toString() => message;
}
