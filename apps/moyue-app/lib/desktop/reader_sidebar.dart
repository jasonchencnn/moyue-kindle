import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../core/reader_tools.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/reader_search_pane.dart';

/// Book navigation and saved marks accessible from the same sidebar.
class ReaderSidebar extends StatefulWidget {
  const ReaderSidebar({
    super.key,
    required this.state,
    required this.searchFocus,
  });

  final AppState state;
  final FocusNode searchFocus;

  @override
  State<ReaderSidebar> createState() => _ReaderSidebarState();
}

class _ReaderSidebarState extends State<ReaderSidebar> {
  AppState get state => widget.state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Material(
      color: t.panel,
      shape: Border(right: BorderSide(color: t.rule)),
      child: Column(
        children: [
          Row(
            children: [
              for (final (index, (label, icon)) in const [
                ('目录', Icons.format_list_bulleted),
                ('书签', Icons.bookmark_outline),
                ('笔记', Icons.edit_note),
                ('书内搜索', Icons.search),
              ].indexed)
                Expanded(
                  child: IconButton(
                    key: ValueKey('reader-sidebar-tab-$index'),
                    tooltip: label,
                    isSelected: index == state.readerSidebarTab,
                    style: IconButton.styleFrom(
                      foregroundColor: index == state.readerSidebarTab
                          ? t.accent
                          : t.ink,
                    ),
                    onPressed: () {
                      state.setReaderSidebarTab(index);
                      if (index == 3) widget.searchFocus.requestFocus();
                    },
                    icon: Icon(icon, size: 19),
                  ),
                ),
            ],
          ),
          const Divider(height: 1),
          Expanded(
            child: IndexedStack(
              index: state.readerSidebarTab,
              children: [
                _contents(),
                _marks(bookmarks: true),
                _marks(bookmarks: false),
                ExcludeFocus(
                  excluding: state.readerSidebarTab != 3,
                  child: ReaderSearchPane(
                    state: state,
                    focusNode: widget.searchFocus,
                    onResult: state.openSearchResult,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _contents() {
    final page = state.position!.page;
    final active = state.toc.where((entry) => entry.page <= page).lastOrNull;
    return ListView(
      padding: const EdgeInsets.symmetric(vertical: 6),
      children: [
        if (state.toc.isEmpty) const ListTile(title: Text('暂无目录')),
        for (final entry in state.toc)
          ListTile(
            dense: true,
            selected: active == entry,
            contentPadding: EdgeInsets.only(
              left: 12 + entry.level.clamp(0, 3) * 8,
              right: 8,
            ),
            title: Text(
              entry.title,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
            onTap: () => state.goToChapter(entry),
          ),
      ],
    );
  }

  Widget _marks({required bool bookmarks}) {
    final notes = state.notes.where(
      (note) => (note.kind == 'bookmark') == bookmarks,
    );
    return ListView(
      padding: const EdgeInsets.symmetric(vertical: 6),
      children: [
        if (notes.isEmpty) ListTile(title: Text(bookmarks ? '暂无书签' : '暂无笔记')),
        for (final (index, note) in notes.indexed)
          ListTile(
            dense: true,
            leading: Icon(
              bookmarks ? Icons.bookmark : Icons.edit_note,
              color: ReaderHighlight.parse(note.color),
              size: 18,
            ),
            title: Text(
              bookmarks
                  ? _bookmarkLabel(note, index)
                  : (note.text ?? note.note).isEmpty
                  ? '整页高亮'
                  : note.text ?? note.note,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
            ),
            onTap: note.xpointer0 == null
                ? null
                : () => state.goToAnchor(note.xpointer0!),
          ),
      ],
    );
  }

  String _bookmarkLabel(ReaderNote note, int index) =>
      state.currentBookmark?.id == note.id
      ? '书签 ${index + 1} · 当前页'
      : '书签 ${index + 1}';
}
