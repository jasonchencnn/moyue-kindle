import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/reader_search_pane.dart';

/// Opens or closes the second book through the reader's existing book library.
Future<void> toggleParallelReader(BuildContext context, AppState state) async {
  if (state.secondaryReader != null) {
    await state.closeSecondary();
    return;
  }
  final candidates = state.books.where(
    (book) => book.hash != state.activeBook?.hash,
  );
  final selected = await showDialog<LibraryBook>(
    context: context,
    builder: (context) => SimpleDialog(
      title: const Text('选择对照书籍'),
      children: [
        if (candidates.isEmpty)
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 24, vertical: 12),
            child: Text('书库中没有其他书籍'),
          ),
        for (final book in candidates)
          SimpleDialogOption(
            key: ValueKey('parallel-book-${book.hash}'),
            onPressed: () => Navigator.pop(context, book),
            child: Text(book.title),
          ),
      ],
    ),
  );
  if (selected != null && context.mounted) await state.openSecondary(selected);
}

/// Splits the reading area while retaining independent right-pane controls.
class ReaderParallel extends StatelessWidget {
  const ReaderParallel({
    super.key,
    required this.state,
    required this.reader,
    required this.primary,
    required this.secondary,
  });

  final AppState state;
  final ParallelReader reader;
  final Widget primary;
  final Widget secondary;

  Future<void> _search(BuildContext context) async {
    final result = await showDialog<ReaderSearchResult>(
      context: context,
      builder: (context) => Dialog(
        child: SizedBox(
          width: 420,
          height: 400,
          child: ReaderSearchPane(
            state: state,
            secondary: true,
            onResult: (result) => Navigator.pop(context, result),
          ),
        ),
      ),
    );
    if (result != null && identical(state.secondaryReader, reader)) {
      await state.openSearchResult(result, secondary: true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final position = reader.position;
    return LayoutBuilder(
      builder: (context, bounds) {
        const divider = 10.0;
        final width = (bounds.maxWidth - divider).clamp(0.0, double.infinity);
        final rightWidth = width * (1 - state.parallelRatio);
        final actionWidth = (rightWidth / 2).clamp(0.0, 40.0);
        final actionSize = BoxConstraints.tightFor(
          width: actionWidth,
          height: 40,
        );
        return Row(
          children: [
            SizedBox(
              key: const Key('parallel-primary-pane'),
              width: width * state.parallelRatio,
              child: primary,
            ),
            MouseRegion(
              cursor: SystemMouseCursors.resizeLeftRight,
              child: GestureDetector(
                key: const Key('parallel-divider'),
                behavior: HitTestBehavior.opaque,
                onHorizontalDragUpdate: width == 0
                    ? null
                    : (event) => state.setParallelRatio(
                        state.parallelRatio + event.delta.dx / width,
                      ),
                child: SizedBox(
                  width: divider,
                  height: double.infinity,
                  child: VerticalDivider(
                    width: divider,
                    thickness: 1,
                    color: t.rule,
                  ),
                ),
              ),
            ),
            Expanded(
              child: Column(
                key: const Key('parallel-secondary-pane'),
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Padding(
                          padding: const EdgeInsets.only(left: 6),
                          child: Text(
                            reader.book.title,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ),
                      SizedBox(
                        width: actionWidth,
                        child: PopupMenuButton<ReaderTocEntry>(
                          padding: EdgeInsets.zero,
                          key: const Key('parallel-secondary-toc'),
                          tooltip: '对照书目录',
                          icon: const Icon(
                            Icons.format_list_bulleted,
                            size: 18,
                          ),
                          enabled: reader.toc.isNotEmpty,
                          onSelected: (entry) =>
                              state.goToAnchor(entry.xpointer, secondary: true),
                          itemBuilder: (_) => [
                            for (final entry in reader.toc)
                              PopupMenuItem(
                                value: entry,
                                child: Text(entry.title),
                              ),
                          ],
                        ),
                      ),
                      IconButton(
                        key: const Key('parallel-secondary-search'),
                        constraints: actionSize,
                        padding: EdgeInsets.zero,
                        tooltip: '搜索对照书',
                        onPressed: () => _search(context),
                        icon: const Icon(Icons.search, size: 18),
                      ),
                    ],
                  ),
                  Expanded(child: secondary),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      IconButton(
                        key: const Key('parallel-secondary-prev'),
                        tooltip: '对照书上一页',
                        constraints: actionSize,
                        padding: EdgeInsets.zero,
                        onPressed: position.page == 0
                            ? null
                            : () => state.turnSecondary(-1),
                        icon: const Icon(Icons.chevron_left),
                      ),
                      Flexible(
                        child: Text(
                          '${position.page + 1} / ${position.pageCount}',
                          key: const Key('parallel-secondary-progress'),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      IconButton(
                        key: const Key('parallel-secondary-next'),
                        tooltip: '对照书下一页',
                        constraints: actionSize,
                        padding: EdgeInsets.zero,
                        onPressed: position.page + 1 >= position.pageCount
                            ? null
                            : () => state.turnSecondary(1),
                        icon: const Icon(Icons.chevron_right),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        );
      },
    );
  }
}
