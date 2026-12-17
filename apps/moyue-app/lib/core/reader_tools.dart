import 'dart:math' as math;

import 'package:flutter/services.dart';

import 'models.dart';

/// Colors stored with the existing reader annotation contract.
enum ReaderHighlight {
  yellow('暖黄', 0xffffd86a, 'yellow'),
  mint('青绿', 0xff87dfb8, 'green'),
  blue('天蓝', 0xff9bd5ff, 'blue'),
  pink('浅粉', 0xffffbaca, 'red'),
  lilac('丁香紫', 0xffd9bef9, 'violet');

  const ReaderHighlight(this.label, this.argb, this.code);

  final String label;
  final int argb;
  final String code;

  Color get color => Color(argb);

  /// Accepts both the current palette and colors synced from other readers.
  static Color? parse(String? code) {
    final alias = switch (code) {
      'pink' => 'red',
      'purple' => 'violet',
      _ => code,
    };
    for (final value in values) {
      if (value.code == alias) return value.color;
    }
    if (code == null || !RegExp(r'^#[0-9a-fA-F]{6}$').hasMatch(code)) {
      return null;
    }
    return Color(0xff000000 | int.parse(code.substring(1), radix: 16));
  }
}

/// Determines the current chapter's share of the reading position.
double chapterProgress(ReaderPosition position, List<ReaderTocEntry> toc) {
  var start = 0;
  var end = position.pageCount;
  for (final chapter in toc) {
    if (chapter.page <= position.page) {
      start = math.max(start, chapter.page);
    } else {
      end = math.min(end, chapter.page);
    }
  }
  return ((position.page - start + 1) / math.max(1, end - start)).clamp(0, 1);
}

/// Formats remaining pages at the observed pace, with a one-minute fallback.
String remainingReadingTime(ReaderPosition position, double secondsPerPage) {
  final pages = math.max(0, position.pageCount - position.page - 1);
  if (pages == 0) return '已到末页';
  final minutes = (pages * secondsPerPage / 60).ceil();
  final hours = minutes ~/ 60;
  final rest = minutes % 60;
  return hours == 0
      ? '预计剩余 $minutes 分钟'
      : '预计剩余 $hours 小时${rest == 0 ? '' : ' $rest 分钟'}';
}

/// Looks up a selection through the platform dictionary when available.
Future<String?> lookupReaderWord(String word) async {
  try {
    final result = await const MethodChannel(
      'moyue/dictionary',
    ).invokeMethod<Object>('lookup', word);
    return switch (result) {
      true => null, // The platform already presented its dictionary.
      final String definition => definition,
      _ => '系统词典未收录该词',
    };
  } on MissingPluginException {
    return '当前平台暂未接入系统词典';
  } on PlatformException {
    return '查询失败，请重试';
  }
}

final _quoteOffset = RegExp(r'\.[0-9]+$');

// Keep block and unknown elements, including their sibling indexes.
// Match the inline list used by native search in reader_search.rs.
const _inlineSteps = {
  'text()',
  'a',
  'abbr',
  'b',
  'bdi',
  'bdo',
  'cite',
  'code',
  'del',
  'dfn',
  'em',
  'emphasis',
  'font',
  'i',
  'ins',
  'kbd',
  'mark',
  'q',
  'rp',
  'rt',
  'ruby',
  's',
  'samp',
  'small',
  'span',
  'strike',
  'strikethrough',
  'strong',
  'sub',
  'sup',
  'time',
  'tt',
  'u',
  'var',
  'wbr',
};

String _blockPath(String pointer) {
  final path = pointer.replaceFirst(_quoteOffset, '');
  var end = path.length;
  while (end > 0) {
    final slash = path.lastIndexOf('/', end - 1);
    if (slash < 0) break;
    final bracket = path.indexOf('[', slash + 1);
    final tag = path.substring(
      slash + 1,
      bracket >= 0 && bracket < end ? bracket : end,
    );
    if (!_inlineSteps.contains(tag)) break;
    end = slash;
  }
  return path.substring(0, end);
}

bool _hasLayoutGap(ReaderWord previous, ReaderWord next) {
  final a = previous.rects.lastOrNull;
  final b = next.rects.firstOrNull;
  if (a == null || b == null) return false;
  final gapX = math.max(a.left, b.left) - math.min(a.right, b.right);
  final gapY = math.max(a.top, b.top) - math.min(a.bottom, b.bottom);
  final height = math.max(a.height, b.height);
  // Match the native search boundary rule, including line and column wraps.
  if (gapY < 0 || (gapX >= 0 && b.top < a.top && b.left < a.left)) {
    return gapX >= height;
  }
  return gapY >= height;
}

/// Reconstructs an excerpt using text offsets or the native word geometry.
String readerExcerpt(ReaderFrame frame, int start, int end) {
  final words = frame.words;
  final first = words[start];
  final last = words[end];
  final text = frame.text;
  if (text != null && first.textStart != null && last.textEnd != null) {
    return text.substring(first.textStart!, last.textEnd!);
  }
  final quote = StringBuffer(first.text);
  final ideograph = RegExp(
    r'[\u{3400}-\u{9fff}\u{f900}-\u{faff}\u{20000}-\u{323af}]',
    unicode: true,
  );
  for (var index = start + 1; index <= end; index++) {
    final previous = words[index - 1];
    final current = words[index];
    if (_blockPath(previous.start) != _blockPath(current.start) ||
        _hasLayoutGap(previous, current)) {
      quote.write('\n');
    } else if (previous.end != current.start &&
        previous.text.isNotEmpty &&
        current.text.isNotEmpty &&
        !(ideograph.hasMatch(String.fromCharCode(previous.text.runes.last)) &&
            ideograph.hasMatch(
              String.fromCharCode(current.text.runes.first),
            ))) {
      quote.write(' ');
    }
    quote.write(current.text);
  }
  return quote.toString();
}

/// Reads page text from the textual frame or reconstructs the selectable words.
String readerPageText(ReaderFrame frame) {
  final text = frame.text;
  if (text != null && text.trim().isNotEmpty) return text;
  if (frame.words.isEmpty) return '';
  return readerExcerpt(frame, 0, frame.words.length - 1);
}

/// A sentence and its UTF-16 start offset in the reconstructed page.
typedef ReaderSentence = ({String text, int offset});

/// Splits mixed-language page text, retaining each sentence's UTF-16 offset.
List<ReaderSentence> splitReaderSentences(String text) => [
  for (final match in RegExp(
    r"""[^。！？；.!?;\r\n]+[。！？；.!?;]*[”’」』"']*""",
  ).allMatches(text))
    if (match[0]!.trim().isNotEmpty)
      (
        text: match[0]!.trim(),
        offset: match.start + match[0]!.length - match[0]!.trimLeft().length,
      ),
];
