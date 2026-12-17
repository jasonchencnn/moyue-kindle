import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/original_book_cover.dart';
import '../widgets/spine_backdrop.dart';
import '../widgets/unified_library.dart';

/// D01. The open shelf, with a focused cover and two independent layouts.
/// Local books and 墨阅云 books share one core library.
class LibraryPage extends StatefulWidget {
  const LibraryPage({super.key, required this.state});

  final AppState state;

  @override
  State<LibraryPage> createState() => _LibraryPageState();
}

class _LibraryPageState extends State<LibraryPage> {
  UnifiedLibraryFilter _filter = UnifiedLibraryFilter.all;

  AppState get state => widget.state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final query = state.query.trim().toLowerCase();
    final matches = state.books.where((book) {
      if (!unifiedMatchesFilter(_filter, state, book)) return false;
      if (query.isEmpty) return true;
      return [
        book.title,
        book.author,
        ...book.tags,
      ].any((value) => value.toLowerCase().contains(query));
    }).toList();
    final focused =
        matches
            .where((book) => book.hash == state.focusedBook?.hash)
            .firstOrNull ??
        matches.firstOrNull;
    final rack = state.shelfViewMode == ShelfViewMode.spineRack;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(
        MoyueSpace.xl,
        MoyueSpace.lg,
        MoyueSpace.xl,
        MoyueSpace.xxl,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          UnifiedLibraryStatusBar(
            state: state,
            prefix: 'desktop-',
            onOpenCloud: () => state.navigate(AppSection.cloud),
          ),
          const SizedBox(height: MoyueSpace.lg),
          if (focused != null)
            _FeaturedBook(
              state: state,
              book: focused,
              onOpen: () => state.openBook(focused),
            )
          else ...[
            Text('书库展台', style: t.pageTitle),
            const SizedBox(height: MoyueSpace.md),
            Text(
              query.isNotEmpty
                  ? '没有找到符合条件的书籍'
                  : _filter == UnifiedLibraryFilter.all
                  ? '导入一本书，开始阅读'
                  : '${_filter.label}筛选下还没有书籍',
              style: t.body.copyWith(color: t.muted, fontSize: 16),
            ),
          ],
          const SizedBox(height: MoyueSpace.xl),
          Container(
            padding: const EdgeInsets.only(bottom: MoyueSpace.md),
            decoration: BoxDecoration(
              border: Border(bottom: BorderSide(color: t.rule)),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Text('藏书', style: t.sectionTitle),
                    const SizedBox(width: 12),
                    Text(
                      '${matches.length} 本',
                      style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
                    ),
                    const Spacer(),
                    SegmentedButton<ShelfViewMode>(
                      key: const Key('library-view'),
                      showSelectedIcon: false,
                      segments: const [
                        ButtonSegment(
                          value: ShelfViewMode.spineRack,
                          label: Text('竖排书脊'),
                        ),
                        ButtonSegment(
                          value: ShelfViewMode.staggeredGallery,
                          label: Text('错落画廊'),
                        ),
                      ],
                      selected: {state.shelfViewMode},
                      onSelectionChanged: (modes) =>
                          state.setShelfViewMode(modes.single),
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                UnifiedLibraryFilterBar(
                  selected: _filter,
                  onSelected: (filter) => setState(() => _filter = filter),
                ),
              ],
            ),
          ),
          if (matches.isNotEmpty)
            rack
                ? _SpineRack(
                    books: matches,
                    focused: focused,
                    state: state,
                    onSelect: (book) {
                      state.focusBook(book);
                      if (state.hasCloudBook(book) &&
                          !state.hasLocalBook(book)) {
                        state.openBook(book);
                      }
                    },
                  )
                : _Gallery(
                    books: matches,
                    focused: focused,
                    state: state,
                    onSelect: (book) {
                      state.focusBook(book);
                      if (state.hasCloudBook(book) &&
                          !state.hasLocalBook(book)) {
                        state.openBook(book);
                      }
                    },
                  ),
        ],
      ),
    );
  }
}

class _FeaturedBook extends StatelessWidget {
  const _FeaturedBook({
    required this.state,
    required this.book,
    required this.onOpen,
  });

  final AppState state;

  final LibraryBook book;
  final VoidCallback? onOpen;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Container(
      clipBehavior: Clip.antiAlias,
      decoration: BoxDecoration(
        color: t.editorial ? t.elevated : t.panel,
        borderRadius: BorderRadius.circular(t.editorial ? 20 : 0),
        border: Border.all(color: t.rule),
      ),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final coverWidth = constraints.maxWidth > 1000 ? 196.0 : 160.0;
          return Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: MoyueSpace.xl,
              vertical: MoyueSpace.lg,
            ),
            child: Row(
              children: [
                Expanded(
                  flex: t.editorial ? 6 : 8,
                  child: Padding(
                    padding: const EdgeInsets.only(right: MoyueSpace.lg),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          'FEATURED · 书库展台',
                          style: t.overline.copyWith(color: t.accent),
                        ),
                        const SizedBox(height: 12),
                        Text(
                          book.title,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: readingTypeface.copyWith(
                            color: t.ink,
                            fontSize: constraints.maxWidth < 800 ? 26 : 32,
                            fontWeight: FontWeight.w700,
                            height: 1.25,
                          ),
                        ),
                        const SizedBox(height: MoyueSpace.sm),
                        Text(
                          [
                            book.author,
                            book.format,
                          ].where((value) => value.isNotEmpty).join('  /  '),
                          style: t.mono.copyWith(
                            color: t.muted,
                            letterSpacing: 0,
                          ),
                        ),
                        if (book.currentPage case final int page)
                          Padding(
                            padding: const EdgeInsets.only(top: MoyueSpace.sm),
                            child: Text(
                              '第 $page / ${book.totalPages ?? '—'} 页',
                              style: t.mono.copyWith(
                                color: t.muted,
                                letterSpacing: 0,
                              ),
                            ),
                          ),
                        const SizedBox(height: MoyueSpace.lg),
                        FilledButton.icon(
                          key: const Key('open-book'),
                          onPressed: onOpen,
                          icon: const Icon(Icons.arrow_outward, size: 17),
                          label: Text(
                            state.hasCloudBook(book) &&
                                    !state.hasLocalBook(book)
                                ? '下载并阅读'
                                : book.currentPage == null
                                ? '开始阅读'
                                : '继续阅读',
                          ),
                        ),
                        const SizedBox(height: MoyueSpace.sm),
                        BookCloudActions(state: state, book: book),
                      ],
                    ),
                  ),
                ),
                Expanded(
                  flex: 5,
                  child: Center(
                    child: Transform.rotate(
                      angle: t.editorial ? -.05 : -.02,
                      child: SizedBox(
                        width: coverWidth,
                        height: coverWidth * 1.36,
                        child: _BookCover(state: state, book: book),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}

const _coverColors = [
  Color(0xff29292b),
  Color(0xff39434d),
  Color(0xff404c3f),
  Color(0xff654f39),
  Color(0xff565258),
  Color(0xff55524a),
  Color(0xff393f44),
];

Color _coverColor(LibraryBook book) {
  final index =
      int.tryParse(book.hash.split('-').last) ??
      book.hash.codeUnits.fold<int>(0, (sum, unit) => sum + unit);
  return _coverColors[index.abs() % _coverColors.length];
}

class _BookCover extends StatelessWidget {
  const _BookCover({required this.state, required this.book});

  final AppState state;

  final LibraryBook book;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return DecoratedBox(
      decoration: BoxDecoration(
        color: _coverColor(book),
        borderRadius: BorderRadius.circular(t.editorial ? 8 : 1),
        boxShadow: const [
          BoxShadow(
            color: Color(0x24000000),
            offset: Offset(6, 10),
            blurRadius: 16,
          ),
        ],
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(t.editorial ? 8 : 1),
        child: OriginalBookCover(
          state: state,
          book: book,
          fallback: Stack(
            fit: StackFit.expand,
            children: [
              if (book.hash == 'demo-0')
                Image.asset(
                  'assets/covers/architecture.jpg',
                  fit: BoxFit.cover,
                  errorBuilder: (_, error, stack) => const SizedBox.shrink(),
                ),
              const DecoratedBox(
                decoration: BoxDecoration(
                  gradient: LinearGradient(
                    colors: [Color(0xB0000000), Colors.transparent],
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                  ),
                ),
              ),
              Align(
                alignment: Alignment.centerLeft,
                child: Container(width: 9, color: const Color(0x42000000)),
              ),
              Padding(
                padding: const EdgeInsets.fromLTRB(17, 15, 10, 12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      book.title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: readingTypeface.copyWith(
                        color: Colors.white,
                        fontSize: 20,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 5),
                    Text(
                      book.author,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: t.mono.copyWith(
                        color: const Color(0xffeee9df),
                        letterSpacing: 0,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SpineRack extends StatelessWidget {
  const _SpineRack({
    required this.books,
    required this.focused,
    required this.onSelect,
    required this.state,
  });

  final List<LibraryBook> books;
  final LibraryBook? focused;
  final ValueChanged<LibraryBook> onSelect;
  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final width = MediaQuery.sizeOf(context).width;
    final spineWidth = ((width - 180) / books.length - 14).clamp(47.0, 118.0);
    return Container(
      key: const Key('spine-rack'),
      decoration: BoxDecoration(
        color: t.editorial ? t.panel : t.console,
        borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
      ),
      margin: const EdgeInsets.only(top: MoyueSpace.md),
      child: Scrollbar(
        interactive: false,
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.fromLTRB(
            MoyueSpace.lg,
            MoyueSpace.md,
            MoyueSpace.lg,
            12,
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              for (final (index, book) in books.indexed)
                Padding(
                  padding: const EdgeInsets.only(right: 7),
                  child: Semantics(
                    button: true,
                    selected: focused?.hash == book.hash,
                    label: book.title,
                    child: InkWell(
                      onTap: () => onSelect(book),
                      child: Container(
                        width: spineWidth + (index % 4) * 5,
                        height: 165 + (index % 3) * 12,
                        clipBehavior: Clip.antiAlias,
                        decoration: BoxDecoration(
                          color: _coverColor(book),
                          border: Border(
                            left: const BorderSide(color: Color(0x75ffffff)),
                            bottom: BorderSide(
                              color: focused?.hash == book.hash
                                  ? t.accent
                                  : const Color(0xff8d8980),
                              width: 3,
                            ),
                          ),
                        ),
                        child: SpineBackdrop(
                          state: state,
                          book: book,
                          fallbackColor: _coverColor(book),
                          imageKey: ValueKey('spine-cover-${book.hash}'),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              vertical: 10,
                              horizontal: 3,
                            ),
                            child: Column(
                              children: [
                                Expanded(
                                  child: Tooltip(
                                    message: book.title,
                                    child: Text(
                                      book.title.runes
                                          .take(state.isDemo ? 8 : 6)
                                          .map(String.fromCharCode)
                                          .join('\n'),
                                      textAlign: TextAlign.center,
                                      style: readingTypeface.copyWith(
                                        color: Colors.white,
                                        fontSize: 15,
                                        height: 1.13,
                                      ),
                                    ),
                                  ),
                                ),
                                if (!state.isDemo)
                                  BookCloudActions(
                                    state: state,
                                    book: book,
                                    compact: true,
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Gallery extends StatelessWidget {
  const _Gallery({
    required this.books,
    required this.focused,
    required this.onSelect,
    required this.state,
  });

  final List<LibraryBook> books;
  final LibraryBook? focused;
  final ValueChanged<LibraryBook> onSelect;
  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return LayoutBuilder(
      key: const Key('staggered-gallery'),
      builder: (context, box) {
        final columns = (box.maxWidth / 160).floor().clamp(3, 7);
        final width = math.min(
          168.0,
          (box.maxWidth - (columns - 1) * MoyueSpace.lg) / columns,
        );
        return Padding(
          padding: const EdgeInsets.only(top: MoyueSpace.md),
          child: Wrap(
            spacing: MoyueSpace.lg,
            runSpacing: MoyueSpace.lg,
            children: [
              for (final (index, book) in books.indexed)
                Padding(
                  padding: EdgeInsets.only(top: index.isEven ? 0 : 16),
                  child: SizedBox(
                    width: width,
                    child: Semantics(
                      button: true,
                      selected: focused?.hash == book.hash,
                      child: InkWell(
                        onTap: () => onSelect(book),
                        borderRadius: BorderRadius.circular(t.controlRadius),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            SizedBox(
                              height: width * 1.36,
                              child: _BookCover(state: state, book: book),
                            ),
                            const SizedBox(height: 12),
                            Text(
                              book.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: t.cardTitle.copyWith(fontSize: 14),
                            ),
                            const SizedBox(height: 2),
                            Text(
                              book.author,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: t.caption,
                            ),
                            BookCloudActions(state: state, book: book),
                            if (book.hash == focused?.hash)
                              Container(
                                margin: const EdgeInsets.only(top: 6),
                                height: 2,
                                color: t.accent,
                              ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}
