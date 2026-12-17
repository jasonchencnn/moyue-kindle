import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/notebook_export.dart';
import '../core/reader_tools.dart';
import '../state/app_state.dart';

/// Shared book note, annotation filter and offline export controls.
class ReaderNotebook extends StatefulWidget {
  const ReaderNotebook({
    super.key,
    required this.state,
    required this.onJump,
    this.allowFileSave = false,
    this.prefix = const [],
    this.foreground,
    this.allowDelete = false,
  });

  final AppState state;
  final ValueChanged<String> onJump;
  final List<Widget> prefix;
  final bool allowFileSave;
  final Color? foreground;
  final bool allowDelete;

  @override
  State<ReaderNotebook> createState() => _ReaderNotebookState();
}

class _ReaderNotebookState extends State<ReaderNotebook> {
  late final _draft = TextEditingController(text: widget.state.bookNote);
  ReaderHighlight? _filter;
  bool _exporting = false;

  Future<void> _export(NotebookFormat format, bool saveFile) async {
    setState(() => _exporting = true);
    try {
      final snapshot = await widget.state.notebookSnapshot();
      if (snapshot == null || !mounted) return;
      final contents = exportNotebook(
        format: format,
        book: snapshot.book,
        bookNote: snapshot.bookNote,
        notes: snapshot.notes,
        exportedAt: DateTime.now(),
      );
      if (saveFile) {
        final extension = format == NotebookFormat.json ? 'json' : 'md';
        final title = snapshot.book.title.replaceAll(
          RegExp(r'[/\\:*?"<>|\x00-\x1f]'),
          '_',
        );
        final location = await getSaveLocation(
          suggestedName: '$title.$extension',
        );
        if (location == null) return;
        await File(location.path).writeAsString(contents);
      } else {
        await Clipboard.setData(ClipboardData(text: contents));
      }
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(saveFile ? '笔记已保存' : '笔记已复制')));
      }
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('导出失败，请重试')));
      }
    } finally {
      if (mounted) setState(() => _exporting = false);
    }
  }

  @override
  void dispose() {
    _draft.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final state = widget.state;
    final foreground = widget.foreground;
    final annotations = state.notes.where(
      (note) =>
          note.kind != 'bookmark' &&
          (_filter == null ||
              ReaderHighlight.parse(note.color) == _filter!.color),
    );
    return ListView(
      padding: widget.allowFileSave
          ? EdgeInsets.zero
          : const EdgeInsets.all(12),
      children: [
        ...widget.prefix,
        TextField(
          key: const Key('book-note-field'),
          controller: _draft,
          minLines: 2,
          maxLines: 6,
          style: TextStyle(color: foreground),
          decoration: const InputDecoration(labelText: '单书手记'),
        ),
        Wrap(
          spacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            TextButton(
              key: const Key('book-note-save'),
              onPressed: () => state.saveBookNote(_draft.text),
              style: TextButton.styleFrom(foregroundColor: foreground),
              child: const Text('保存手记'),
            ),
            PopupMenuButton<(NotebookFormat, bool)>(
              key: const Key('notebook-export'),
              enabled: !_exporting,
              tooltip: '导出笔记',
              onSelected: (option) => _export(option.$1, option.$2),
              itemBuilder: (_) => [
                const PopupMenuItem(
                  value: (NotebookFormat.markdown, false),
                  child: Text('复制 Markdown'),
                ),
                const PopupMenuItem(
                  value: (NotebookFormat.json, false),
                  child: Text('复制 JSON'),
                ),
                if (widget.allowFileSave) ...[
                  const PopupMenuItem(
                    value: (NotebookFormat.markdown, true),
                    child: Text('保存 Markdown 文件'),
                  ),
                  const PopupMenuItem(
                    value: (NotebookFormat.json, true),
                    child: Text('保存 JSON 文件'),
                  ),
                ],
              ],
              icon: Icon(Icons.file_download_outlined, color: foreground),
            ),
          ],
        ),
        Wrap(
          key: const Key('notebook-color-filter'),
          spacing: 6,
          children: [
            for (final color in [null, ...ReaderHighlight.values])
              ChoiceChip(
                key: ValueKey('notebook-filter-${color?.code ?? 'all'}'),
                label: Text(color?.label ?? '全部'),
                avatar: color == null
                    ? null
                    : Icon(Icons.circle, size: 12, color: color.color),
                selected: _filter == color,
                onSelected: (_) => setState(() => _filter = color),
              ),
          ],
        ),
        if (annotations.isEmpty)
          Text('还没有批注', style: TextStyle(color: foreground)),
        for (final note in annotations)
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(
              note.note.isNotEmpty ? note.note : note.text ?? '整页高亮',
              style: TextStyle(color: foreground),
            ),
            leading: note.style == 'highlight'
                ? Icon(
                    Icons.circle,
                    size: 14,
                    color: ReaderHighlight.parse(note.color),
                  )
                : null,
            onTap: note.xpointer0 == null
                ? null
                : () => widget.onJump(note.xpointer0!),
            trailing: !widget.allowDelete
                ? null
                : IconButton(
                    color: foreground,
                    tooltip: '删除批注',
                    onPressed: state.busy ? null : () => state.deleteNote(note),
                    icon: const Icon(Icons.delete_outline, size: 18),
                  ),
          ),
      ],
    );
  }
}
