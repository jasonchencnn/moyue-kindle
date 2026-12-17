import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../core/reader_tools.dart';
import '../state/app_state.dart';
import 'native_reader_frame.dart';
import 'reader_tools.dart';

/// Keeps selection, saved annotations and search matches aligned with the page.
class ReaderWordCanvas extends StatefulWidget {
  const ReaderWordCanvas({
    super.key,
    required this.state,
    required this.frame,
    required this.child,
    this.secondary = false,
    this.text,
    this.textStyle,
    this.textOffset = 0,
    this.keepLongPress = false,
    this.onWordTap,
    this.onEmptyTap,
    this.onEmptyLongPress,
    this.onCompanion,
  });

  final AppState state;
  final ReaderFrame frame;
  final Widget child;
  final bool secondary;
  final String? text;
  final TextStyle? textStyle;
  final int textOffset;
  final bool keepLongPress;
  final bool Function(Offset globalPosition)? onWordTap;
  final ValueChanged<Offset>? onEmptyTap;
  final VoidCallback? onEmptyLongPress;
  final void Function(String excerpt, String anchor)? onCompanion;

  @override
  State<ReaderWordCanvas> createState() => _ReaderWordCanvasState();
}

class _ReaderWordCanvasState extends State<ReaderWordCanvas> {
  int? _start;
  int? _end;
  int? _dragOrigin;
  bool _dragging = false;

  List<ReaderWord> get words => widget.frame.words;

  @override
  void didUpdateWidget(covariant ReaderWordCanvas oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.frame != widget.frame) {
      _start = _end = _dragOrigin = null;
      _dragging = false;
    }
  }

  List<List<Rect>> _geometry(
    BuildContext context,
    double width,
    double height,
  ) {
    final text = widget.text;
    if (text == null) {
      final frame = widget.frame;
      final dpr = MediaQuery.devicePixelRatioOf(context);
      final source = Size(frame.width.toDouble(), frame.height.toDouble());
      final bounds = Size(width, height);
      final fitted = applyBoxFit(
        BoxFit.scaleDown,
        Size(source.width / dpr, source.height / dpr),
        bounds,
      );
      final target = Alignment.center.inscribe(
        fitted.destination,
        Offset.zero & bounds,
      );
      return [
        for (final word in words)
          [
            for (final rect in word.rects)
              Rect.fromLTWH(
                target.left + rect.left * target.width / source.width,
                target.top + rect.top * target.height / source.height,
                rect.width * target.width / source.width,
                rect.height * target.height / source.height,
              ),
          ],
      ];
    }
    final painter = TextPainter(
      text: TextSpan(
        text: text,
        style: DefaultTextStyle.of(context).style.merge(widget.textStyle),
      ),
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
      locale: Localizations.maybeLocaleOf(context),
    )..layout(maxWidth: width);
    try {
      return [
        for (final word in words)
          [
            if (word.textStart != null &&
                word.textEnd != null &&
                word.textStart! >= widget.textOffset &&
                word.textEnd! <= widget.textOffset + text.length)
              for (final box in painter.getBoxesForSelection(
                TextSelection(
                  baseOffset: word.textStart! - widget.textOffset,
                  extentOffset: word.textEnd! - widget.textOffset,
                ),
              ))
                box.toRect(),
          ],
      ];
    } finally {
      painter.dispose();
    }
  }

  // A line break may split a token after repagination. Its original anchor is
  // still inside the same text node, at a position within the new word.
  int? _offsetInWord(String anchor, ReaderWord word) {
    final endOfPath = anchor.lastIndexOf('.');
    if (endOfPath < 0) return null;
    final offset = int.tryParse(anchor.substring(endOfPath + 1));
    final prefix = anchor.substring(0, endOfPath + 1);
    if (offset == null ||
        !word.start.startsWith(prefix) ||
        !word.end.startsWith(prefix)) {
      return null;
    }
    final start = int.tryParse(word.start.substring(prefix.length));
    final end = int.tryParse(word.end.substring(prefix.length));
    if (start == null || end == null || offset <= start || offset >= end) {
      return null;
    }
    return offset;
  }

  (int, int)? _range(String start, String end) {
    var first = words.indexWhere((word) => word.start == start);
    var last = words.lastIndexWhere((word) => word.end == end);
    if (first < 0) {
      first = words.indexWhere((word) => _offsetInWord(start, word) != null);
    }
    if (last < 0) {
      last = words.lastIndexWhere((word) => _offsetInWord(end, word) != null);
    }
    if (first < 0 && last < 0) return null;
    // A range that crosses a page boundary continues to the visible edge.
    first = math.max(0, first);
    if (last < 0) last = words.length - 1;
    return last >= first ? (first, last) : null;
  }

  String _quote(int start, int end) => readerExcerpt(widget.frame, start, end);

  void _select(int index, {bool drag = false}) {
    if (index < 0) return;
    setState(() {
      _start = _end = !drag && _start == index && _end == index ? null : index;
      _dragging = drag;
    });
  }

  void _track(int index) {
    if (index < 0 || _start == null || index == _end) return;
    setState(() => _end = index);
  }

  void _finishDrag() {
    if (_dragging) setState(() => _dragging = false);
  }

  Future<void> _showNote(int start, int end, String quote) async {
    var comment = '';
    final existing =
        (widget.secondary
                ? widget.state.secondaryReader?.notes
                : widget.state.notes)
            ?.where(
              (note) =>
                  note.xpointer0 == words[start].start &&
                  note.xpointer1 == words[end].end,
            )
            .lastOrNull;
    comment = existing?.note ?? '';
    final frame = widget.frame;
    final accepted = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('选区笔记'),
        content: TextFormField(
          key: const Key('word-note-field'),
          initialValue: comment,
          autofocus: true,
          maxLines: 4,
          onChanged: (value) => comment = value,
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('取消'),
          ),
          FilledButton(
            key: const Key('word-note-save'),
            onPressed: () => Navigator.pop(context, true),
            child: const Text('保存'),
          ),
        ],
      ),
    );
    if (accepted != true || !mounted || widget.frame != frame) return;
    await _save(start, end, quote, comment: comment);
  }

  Future<void> _save(
    int start,
    int end,
    String quote, {
    ReaderHighlight? color,
    String? comment,
  }) async {
    await widget.state.saveWordSelection(
      widget.frame,
      words[start],
      words[end],
      quote,
      color: color,
      comment: comment,
      secondary: widget.secondary,
    );
    if (mounted && widget.state.error == null) {
      setState(() => _start = _end = null);
    }
  }

  Future<void> _lookUp(String quote) async {
    String? definition;
    if (defaultTargetPlatform == TargetPlatform.android) {
      try {
        final service = DefaultProcessTextService();
        final actions = await service.queryTextActions();
        if (!mounted) return;
        if (actions.isNotEmpty) {
          final action = await showDialog<ProcessTextAction>(
            context: context,
            builder: (context) => SimpleDialog(
              title: const Text('选择查词应用'),
              children: [
                for (final action in actions)
                  SimpleDialogOption(
                    onPressed: () => Navigator.pop(context, action),
                    child: Text(action.label),
                  ),
              ],
            ),
          );
          if (action != null) {
            await service.processTextAction(action.id, quote, true);
          }
          return;
        }
      } on PlatformException {
        definition = '无法打开查词应用';
      } on MissingPluginException {
        // Some Android devices do not expose text-processing apps.
      }
      definition ??= '没有可用的查词应用';
    } else {
      definition = await lookupReaderWord(quote);
    }
    if (!mounted || definition == null) return;
    await showDialog<void>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(quote),
        content: Text(definition!),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('关闭'),
          ),
        ],
      ),
    );
  }

  Widget _toolbar(int start, int end) {
    final quote = _quote(start, end);
    return Material(
      borderRadius: BorderRadius.circular(10),
      elevation: 5,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          key: const Key('reader-word-toolbar'),
          mainAxisSize: MainAxisSize.min,
          children: [
            HighlightPalette(
              onSelected: (color) => _save(start, end, quote, color: color),
            ),
            IconButton(
              tooltip: '写笔记',
              visualDensity: VisualDensity.compact,
              onPressed: () => _showNote(start, end, quote),
              icon: const Icon(Icons.edit_note),
            ),
            IconButton(
              tooltip: '复制',
              visualDensity: VisualDensity.compact,
              onPressed: () => Clipboard.setData(ClipboardData(text: quote)),
              icon: const Icon(Icons.copy_outlined),
            ),
            IconButton(
              tooltip: '查词',
              visualDensity: VisualDensity.compact,
              onPressed: () => _lookUp(quote),
              icon: const Icon(Icons.menu_book_outlined),
            ),
            if (widget.onCompanion case final open?)
              IconButton(
                key: const Key('reader-word-companion'),
                tooltip: 'AI 伴读',
                visualDensity: VisualDensity.compact,
                onPressed: () => open(quote, words[start].start),
                icon: const Icon(Icons.auto_awesome_outlined),
              ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (words.isEmpty) return widget.child;
    return LayoutBuilder(
      builder: (context, constraints) {
        final geometry = _geometry(
          context,
          constraints.maxWidth,
          constraints.maxHeight,
        );
        int hit(Offset point) => geometry.indexWhere(
          (rects) => rects.any((rect) => rect.contains(point)),
        );
        final notes = widget.secondary
            ? widget.state.secondaryReader?.notes ?? const <ReaderNote>[]
            : widget.state.notes;
        final marks = <({Rect rect, Color color, bool search})>[];
        void mark((int, int)? range, Color color, {bool search = false}) {
          if (range == null) return;
          for (var index = range.$1; index <= range.$2; index++) {
            marks.addAll(
              geometry[index].map(
                (rect) => (rect: rect, color: color, search: search),
              ),
            );
          }
        }

        for (final note in notes) {
          final color = ReaderHighlight.parse(note.color);
          final start = note.xpointer0;
          final end = note.xpointer1;
          if (note.style == 'highlight' &&
              color != null &&
              start != null &&
              end != null &&
              start != end) {
            final coversPage = widget.state.highlightCoversPage(
              note.id,
              widget.frame.position.page,
              secondary: widget.secondary,
            );
            mark(
              coversPage ? (0, words.length - 1) : _range(start, end),
              color.withValues(alpha: .43),
            );
          }
        }
        final match = widget.secondary
            ? widget.state.secondarySearchMatch
            : widget.state.searchMatch;
        if (match?.page == widget.frame.position.page && match?.end != null) {
          mark(
            _range(match!.anchor, match.end!),
            const Color(0xfff3b035),
            search: true,
          );
        }
        final start = _start;
        final end = _end;
        final range = start == null || end == null
            ? null
            : (math.min(start, end), math.max(start, end));
        if (range != null) mark(range, const Color(0x55748fe3));
        final target = range == null ? null : geometry[range.$2].lastOrNull;
        final selectsOnLongPress = widget.onEmptyLongPress != null;
        final canPan =
            range != null || !(widget.keepLongPress || selectsOnLongPress);
        return Stack(
          children: [
            widget.child,
            Positioned.fill(
              child: Listener(
                onPointerDown: (event) =>
                    _dragOrigin = hit(event.localPosition),
                child: GestureDetector(
                  behavior: widget.onEmptyTap == null
                      ? HitTestBehavior.deferToChild
                      : HitTestBehavior.opaque,
                  onTapUp: (event) {
                    final index = hit(event.localPosition);
                    if (index < 0) {
                      widget.onEmptyTap?.call(event.globalPosition);
                      return;
                    }
                    if (widget.onWordTap?.call(event.globalPosition) ?? false) {
                      return;
                    }
                    _select(index);
                  },
                  onLongPressStart: selectsOnLongPress
                      ? (event) {
                          final index = hit(event.localPosition);
                          if (index < 0) {
                            widget.onEmptyLongPress?.call();
                          } else {
                            _select(index, drag: true);
                          }
                        }
                      : null,
                  onLongPressMoveUpdate: selectsOnLongPress
                      ? (event) => _track(hit(event.localPosition))
                      : null,
                  onLongPressEnd: selectsOnLongPress
                      ? (_) => _finishDrag()
                      : null,
                  onLongPressCancel: selectsOnLongPress ? _finishDrag : null,
                  supportedDevices: const {
                    PointerDeviceKind.mouse,
                    PointerDeviceKind.touch,
                    PointerDeviceKind.stylus,
                    PointerDeviceKind.trackpad,
                  },
                  onPanStart: canPan
                      ? (event) => _select(
                          _dragOrigin ?? hit(event.localPosition),
                          drag: true,
                        )
                      : null,
                  onPanUpdate: canPan
                      ? (event) => _track(hit(event.localPosition))
                      : null,
                  onPanEnd: canPan ? (_) => _finishDrag() : null,
                  onPanCancel: canPan ? _finishDrag : null,
                  child: CustomPaint(
                    key: const Key('reader-word-overlay'),
                    painter: ReaderWordPainter(geometry, marks),
                  ),
                ),
              ),
            ),
            if (!_dragging && target != null && range != null)
              Positioned(
                top: target.center.dy > 48
                    ? target.top - 46
                    : target.bottom + 3,
                left: 0,
                right: 0,
                child: Align(
                  alignment: Alignment.center,
                  child: _toolbar(range.$1, range.$2),
                ),
              ),
          ],
        );
      },
    );
  }
}

/// Page-space geometry after applying the same transform as the displayed page.
class ReaderWordPainter extends CustomPainter {
  ReaderWordPainter(this.words, this.marks);

  final List<List<Rect>> words;
  final List<({Rect rect, Color color, bool search})> marks;

  @override
  bool hitTest(Offset position) =>
      words.any((boxes) => boxes.any((box) => box.contains(position)));

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint();
    for (final mark in marks) {
      final rect = RRect.fromRectAndRadius(mark.rect, const Radius.circular(2));
      paint
        ..style = PaintingStyle.fill
        ..color = mark.search ? mark.color.withValues(alpha: .35) : mark.color;
      canvas.drawRRect(rect, paint);
      if (mark.search) {
        paint
          ..color = mark.color
          ..style = PaintingStyle.stroke;
        canvas.drawRRect(rect, paint);
      }
    }
  }

  @override
  bool shouldRepaint(covariant ReaderWordPainter oldDelegate) => true;
}

/// Shared bitmap display and hit testing for both platforms and panes.
class ReaderBitmapPage extends StatelessWidget {
  const ReaderBitmapPage({
    super.key,
    required this.state,
    required this.frame,
    required this.filter,
    this.secondary = false,
    this.onEmptyTap,
    this.onEmptyLongPress,
    this.onCompanion,
  });

  final AppState state;
  final ReaderFrame frame;
  final ColorFilter filter;
  final bool secondary;
  final ValueChanged<Offset>? onEmptyTap;
  final VoidCallback? onEmptyLongPress;
  final void Function(String excerpt, String anchor)? onCompanion;

  @override
  Widget build(BuildContext context) => ReaderWordCanvas(
    state: state,
    frame: frame,
    secondary: secondary,
    onEmptyTap: onEmptyTap,
    onEmptyLongPress: onEmptyLongPress,
    onCompanion: onCompanion,
    child: SizedBox.expand(
      child: Center(
        child: ColorFiltered(
          colorFilter: filter,
          child: NativeReaderFrame(frame: frame),
        ),
      ),
    ),
  );
}
