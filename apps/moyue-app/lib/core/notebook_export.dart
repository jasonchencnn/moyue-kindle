import 'dart:convert';

import 'models.dart';

enum NotebookFormat { markdown, json }

/// Serializes a single book's annotations in the current reading order.
String exportNotebook({
  required NotebookFormat format,
  required LibraryBook book,
  required String bookNote,
  required List<LocatedReaderNote> notes,
  required DateTime exportedAt,
}) {
  final timestamp = exportedAt.toUtc().toIso8601String();
  if (format == NotebookFormat.json) {
    return const JsonEncoder.withIndent('  ').convert({
      'title': book.title,
      'author': book.author,
      'book_hash': book.hash,
      'exported_at': timestamp,
      'book_note': bookNote,
      'annotations': [
        for (final entry in notes)
          {
            'id': entry.note.id,
            'kind': entry.note.kind,
            'chapter': entry.chapter,
            'page': entry.page == null ? null : entry.page! + 1,
            'color': entry.note.color,
            'quote': entry.note.text,
            'note': entry.note.note,
            'start_xpointer': entry.note.xpointer0,
            'end_xpointer': entry.note.xpointer1,
            'cfi': entry.note.cfi,
          },
      ],
    });
  }

  final markdown = StringBuffer('# ${book.title}\n\n')
    ..writeln('作者 · ${book.author}')
    ..writeln()
    ..writeln('导出时间 · $timestamp')
    ..writeln()
    ..writeln('## 单书手记')
    ..writeln()
    ..writeln(bookNote)
    ..writeln()
    ..writeln('## 书签与批注');
  String? chapter;
  for (final entry in notes) {
    final group = entry.chapter ?? '正文';
    if (chapter != group) {
      chapter = group;
      markdown
        ..writeln()
        ..writeln('### $group');
    }
    final note = entry.note;
    final type = note.kind == 'bookmark' ? '书签' : '批注';
    final location = entry.page == null ? '位置未解析' : '第 ${entry.page! + 1} 页';
    final color = note.color == null ? '' : ' · ${note.color}';
    markdown
      ..writeln()
      ..writeln('- $location · $type$color');
    if (note.text case final String quote when quote.isNotEmpty) {
      for (final line in const LineSplitter().convert(quote)) {
        markdown.writeln('  > $line');
      }
    }
    if (note.note.isNotEmpty) {
      markdown.writeln();
      for (final line in const LineSplitter().convert(note.note)) {
        markdown.writeln('  $line');
      }
    }
  }
  return markdown.toString();
}
