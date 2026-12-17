import 'dart:ui' show Rect;
import 'dart:convert';
import 'dart:typed_data';

typedef Json = Map<String, dynamic>;

/// A shelf entry. Stored shelf progress is one-based, as in the SDK.
class LibraryBook {
  const LibraryBook({
    required this.hash,
    required this.title,
    required this.author,
    required this.format,
    this.localPath,
    this.fileKey,
    this.currentPage,
    this.totalPages,
    this.groupId,
    this.groupName,
    this.tags = const [],
    this.readingStatus,
    this.coverHash,
    this.metadataJson,
    this.updatedAtMs,
  });

  factory LibraryBook.fromJson(Json json) => LibraryBook(
    hash: json['book_hash'] as String,
    title: json['title'] as String,
    author: json['author'] as String,
    format: json['format'] as String,
    localPath: json['local_path'] as String?,
    fileKey: json['file_key'] as String?,
    currentPage: json['current_page'] as int?,
    totalPages: json['total_pages'] as int?,
    groupId: json['group_id'] as String?,
    groupName: json['group_name'] as String?,
    tags: List<String>.unmodifiable(json['tags'] as List? ?? const []),
    readingStatus: json['reading_status'] as String?,
    coverHash: json['cover_hash'] as String?,
    metadataJson: json['metadata_json'] as String?,
    updatedAtMs: json['updated_at_ms'] as int?,
  );

  final String hash;
  final String title;
  final String author;
  final String format;
  final String? localPath;
  final String? fileKey;
  final int? currentPage;
  final int? totalPages;
  final String? groupId;
  final String? groupName;
  final List<String> tags;
  final String? readingStatus;
  final String? coverHash;
  final String? metadataJson;
  final int? updatedAtMs;
}

/// An active account session with only UI-safe fields.
class AuthSession {
  const AuthSession(this.userId, this.email, this.expiresAtMs);

  factory AuthSession.fromJson(Json json) => AuthSession(
    json['user_id'] as String,
    json['email'] as String?,
    json['expires_at_ms'] as int,
  );

  final String userId;
  final String? email;
  final int expiresAtMs;
}

/// A reader's zero-based page and native document anchor.
class ReaderPosition {
  const ReaderPosition(this.page, this.pageCount, this.xpointer, this.fraction);

  factory ReaderPosition.fromJson(Json json) => ReaderPosition(
    json['page'] as int,
    json['page_count'] as int,
    json['xpointer'] as String,
    (json['fraction'] as num).toDouble(),
  );

  final int page;
  final int pageCount;
  final String xpointer;
  final double fraction;
}

Rect _readerRect(Json value) => Rect.fromLTWH(
  (value['x'] as num).toDouble(),
  (value['y'] as num).toDouble(),
  (value['width'] as num).toDouble(),
  (value['height'] as num).toDouble(),
);

/// A selectable range in reading order. Text adapters also send text offsets.
class ReaderWord {
  const ReaderWord(
    this.text,
    this.start,
    this.end,
    this.rects,
    this.textStart,
    this.textEnd,
  );

  factory ReaderWord.fromJson(Json json) => ReaderWord(
    json['text'] as String,
    json['start_xpointer'] as String,
    json['end_xpointer'] as String,
    (json['rects'] as List).cast<Json>().map(_readerRect).toList(),
    json['text_start'] as int?,
    json['text_end'] as int?,
  );

  final String text;
  final String start;
  final String end;
  final List<Rect> rects;
  final int? textStart;
  final int? textEnd;
}

/// A search match or a matching navigation item.
class ReaderSearchResult {
  const ReaderSearchResult(
    this.label,
    this.anchor,
    this.detail, {
    this.page,
    this.end,
    this.rects = const [],
  });

  factory ReaderSearchResult.fromJson(Json json) {
    final page = json['page'] as int;
    return ReaderSearchResult(
      json['snippet'] as String,
      json['xpointer'] as String,
      '第 ${page + 1} 页',
      page: page,
      end: json['end_xpointer'] as String,
      rects: (json['rects'] as List).cast<Json>().map(_readerRect).toList(),
    );
  }

  final String label;
  final String anchor;
  final String detail;
  final int? page;
  final String? end;
  final List<Rect> rects;
}

/// Rendered native RGBA or selectable local demo text.
class ReaderFrame {
  const ReaderFrame({
    required this.position,
    this.text,
    this.pixels,
    this.width = 0,
    this.height = 0,
    this.stride = 0,
    this.words = const [],
  });

  factory ReaderFrame.fromJson(Json json) => ReaderFrame(
    position: ReaderPosition.fromJson(json),
    text: json['text'] as String?,
    pixels: switch (json['pixels'] ?? json['rgba_base64']) {
      final Uint8List rgba => rgba,
      final String rgba => base64Decode(rgba),
      _ => null,
    },
    width: json['width'] as int? ?? 0,
    height: json['height'] as int? ?? 0,
    stride: json['stride'] as int? ?? 0,
  );

  final ReaderPosition position;
  final String? text;
  final Uint8List? pixels;
  final int width;
  final int height;
  final int stride;
  final List<ReaderWord> words;

  ReaderFrame withWords(List<ReaderWord> words) => ReaderFrame(
    position: position,
    text: text,
    pixels: pixels,
    width: width,
    height: height,
    stride: stride,
    words: words,
  );
}

/// A chapter and its position in the currently paginated document.
class ReaderTocEntry {
  const ReaderTocEntry(this.title, this.page, this.level, this.xpointer);

  factory ReaderTocEntry.fromJson(Json json) => ReaderTocEntry(
    json['title'] as String,
    json['page'] as int,
    json['level'] as int? ?? 0,
    json['xpointer'] as String,
  );

  final String title;
  final int page;
  final int level;
  final String xpointer;
}

/// One saved annotation or bookmark, including server-synced anchors.
class ReaderNote {
  const ReaderNote({
    required this.id,
    required this.note,
    required this.kind,
    this.xpointer0,
    this.xpointer1,
    this.cfi,
    this.text,
    this.style,
    this.color,
  });

  factory ReaderNote.fromJson(Json json) => ReaderNote(
    id: json['id'] as String,
    note: json['note'] as String,
    kind: json['kind'] as String,
    xpointer0: json['xpointer0'] as String?,
    xpointer1: json['xpointer1'] as String?,
    cfi: json['cfi'] as String?,
    text: json['text'] as String?,
    style: json['style'] as String?,
    color: json['color'] as String?,
  );

  final String id;
  final String note;
  final String kind;
  final String? xpointer0;
  final String? xpointer1;
  final String? cfi;
  final String? text;
  final String? style;
  final String? color;
}

/// Annotation with its resolved location in the current pagination.
typedef LocatedReaderNote = ({ReaderNote note, int? page, String? chapter});

/// Byte counts returned by GET /api/storage/stats.
class StorageQuota {
  const StorageQuota(this.usage, this.quota);

  factory StorageQuota.fromJson(Json json) => StorageQuota(
    (json['usedBytes'] ?? json['usage'] ?? json['used_bytes']) as int,
    (json['quotaBytes'] ?? json['quota'] ?? json['quota_bytes']) as int,
  );

  final int usage;
  final int quota;

  int get remaining => usage >= quota ? 0 : quota - usage;
  double get fraction => quota <= 0 ? 0 : (usage / quota).clamp(0.0, 1.0);
}

/// Formats a byte count into a concise human-readable storage readout.
String formatStorageBytes(int bytes) {
  if (bytes >= 1 << 30) return '${(bytes / (1 << 30)).toStringAsFixed(2)} GiB';
  if (bytes >= 1 << 20) return '${(bytes / (1 << 20)).toStringAsFixed(1)} MiB';
  if (bytes >= 1 << 10) return '${(bytes / (1 << 10)).toStringAsFixed(1)} KiB';
  return '$bytes B';
}

/// Cloud objects attached to the metadata stored in the local profile.
class CloudBookFiles {
  CloudBookFiles.fromJson(Json json)
    : fileKey = json['file_key'] as String,
      coverKey = json['cover_key'] as String?,
      keys = List.unmodifiable((json['keys'] as List).cast<String>());

  final String fileKey;
  final String? coverKey;
  final List<String> keys;
}
