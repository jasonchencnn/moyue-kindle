import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';
import 'package:path_provider/path_provider.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/spine_backdrop.dart';
import '../widgets/unified_library.dart';
import 'mobile_widgets.dart';
import 'mobile_zlibrary_page.dart';

/// Opens a local book through the platform picker.
typedef MobileBookPicker = Future<XFile?> Function();

/// Local ebook formats accepted by the mobile importer.
const mobileBookTypeGroup = XTypeGroup(
  label: '电子书',
  extensions: ['epub', 'txt', 'pdf', 'mobi', 'azw3', 'fb2'],
  mimeTypes: [
    'application/epub+zip',
    'text/plain',
    'application/pdf',
    'application/x-mobipocket-ebook',
    'application/vnd.amazon.ebook',
    'application/x-fictionbook+xml',
    'application/octet-stream',
  ],
  uniformTypeIdentifiers: [
    'org.idpf.epub-container',
    'public.plain-text',
    'com.adobe.pdf',
    'public.xml',
    'public.data',
  ],
);

/// Opens the platform file picker filtered to the supported ebook formats.
Future<XFile?> pickMobileBookFile() =>
    openFile(acceptedTypeGroups: const [mobileBookTypeGroup]);

/// Stage directory for picked files whose Android SAF path is not readable.
const mobileImportDirectoryName = 'imported_books';

/// M02. Mobile library that presents 墨阅云 and local books as one core shelf.
class MobileLibraryPage extends StatefulWidget {
  const MobileLibraryPage({
    super.key,
    required this.state,
    this.pickBook,
    this.documentsDirectory,
  });

  final AppState state;

  /// Overrides the platform picker; used by widget tests.
  final MobileBookPicker? pickBook;

  /// Overrides the app documents directory used to stage SAF byte selections.
  final Future<Directory> Function()? documentsDirectory;

  @override
  State<MobileLibraryPage> createState() => _MobileLibraryPageState();
}

class _MobileLibraryPageState extends State<MobileLibraryPage> {
  UnifiedLibraryFilter _filter = UnifiedLibraryFilter.all;
  bool _showSearch = false;
  bool _importing = false;
  late final TextEditingController _search = TextEditingController(
    text: widget.state.query,
  );

  AppState get state => widget.state;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  List<LibraryBook> _filteredBooks() {
    final query = state.query.trim().toLowerCase();
    return state.books.where((book) {
      if (!unifiedMatchesFilter(_filter, state, book)) return false;
      if (query.isEmpty) return true;
      return [
        book.title,
        book.author,
        ...book.tags,
      ].any((v) => v.toLowerCase().contains(query));
    }).toList();
  }

  /// Picks one local ebook and hands a readable path to the native importer.
  ///
  /// Android SAF can expose a content URI whose [XFile.path] is empty or points
  /// outside the app sandbox. In that case the bytes are copied into
  /// `Documents/imported_books/` before calling [AppState.importBook].
  Future<void> _importBook() async {
    if (_importing) return;
    setState(() => _importing = true);
    try {
      final file = await (widget.pickBook ?? pickMobileBookFile)();
      if (file == null) {
        _showImportMessage('已取消导入');
        return;
      }
      final localPath = await _stageBookFile(file);
      await state.importBook(localPath);
      if (!mounted) return;
      final error = state.error;
      if (error != null) {
        _showImportMessage('导入失败：$error');
        return;
      }
      setState(() {
        _filter = UnifiedLibraryFilter.all;
        _showSearch = false;
      });
      _showImportMessage(
        '已导入《${state.focusedBook?.title ?? _bookFileName(file)}》',
      );
    } catch (error) {
      if (!mounted) return;
      _showImportMessage('导入失败：${_describeImportError(error)}');
    } finally {
      if (mounted) setState(() => _importing = false);
    }
  }

  Future<String> _stageBookFile(XFile file) async {
    final path = file.path;
    if (path.isNotEmpty) {
      try {
        if (await File(path).exists()) return path;
      } on FileSystemException {
        // Fall back to the bytes exposed by the picker.
      }
    }

    final bytes = await file.readAsBytes();
    if (bytes.isEmpty) {
      throw const _MobileImportException('所选文件为空');
    }
    final documents =
        await (widget.documentsDirectory ?? getApplicationDocumentsDirectory)();
    final directory = Directory(
      '${documents.path}${Platform.pathSeparator}$mobileImportDirectoryName',
    );
    await directory.create(recursive: true);
    final target = await _availableImportFile(directory, _bookFileName(file));
    await target.writeAsBytes(bytes, flush: true);
    return target.path;
  }

  /// Avoids replacing an earlier import that used the same display name.
  Future<File> _availableImportFile(Directory directory, String name) async {
    var candidate = File('${directory.path}${Platform.pathSeparator}$name');
    if (!await candidate.exists()) return candidate;

    final dot = name.lastIndexOf('.');
    final stem = dot > 0 ? name.substring(0, dot) : name;
    final extension = dot > 0 ? name.substring(dot) : '';
    for (var index = 2; index < 1000; index++) {
      candidate = File(
        '${directory.path}${Platform.pathSeparator}'
        '$stem ($index)$extension',
      );
      if (!await candidate.exists()) return candidate;
    }
    throw const _MobileImportException('无法为导入文件分配名称');
  }

  String _bookFileName(XFile file) {
    final raw = file.path.isNotEmpty ? file.path : file.name;
    final base = raw.split(RegExp(r'[/\\]')).last.trim();
    final safe = base
        .replaceAll(RegExp(r'[\x00-\x1f]'), '_')
        .replaceAll(RegExp(r'^\.+$'), '')
        .trim();
    if (safe.isEmpty) {
      final extension = _extensionForMimeType(file.mimeType) ?? '.book';
      return 'imported-${DateTime.now().millisecondsSinceEpoch}$extension';
    }
    if (safe.contains('.')) return safe;
    final extension = _extensionForMimeType(file.mimeType);
    return extension == null ? safe : '$safe$extension';
  }

  String? _extensionForMimeType(String? mimeType) {
    final normalized = mimeType?.split(';').first.trim().toLowerCase();
    return switch (normalized) {
      'application/epub+zip' => '.epub',
      'text/plain' => '.txt',
      'application/pdf' => '.pdf',
      'application/x-mobipocket-ebook' => '.mobi',
      'application/vnd.amazon.ebook' => '.azw3',
      'application/x-fictionbook+xml' => '.fb2',
      'application/octet-stream' => '.bin',
      _ => null,
    };
  }

  String _describeImportError(Object error) => switch (error) {
    _MobileImportException() => error.message,
    FileSystemException() => '无法读取所选文件，请重新选择',
    _ => '$error',
  };

  void _showImportMessage(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(message)));
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final books = _filteredBooks();
    final isSpineRack = state.shelfViewMode == ShelfViewMode.spineRack;
    final featured =
        books.where((b) => b.hash == state.focusedBook?.hash).firstOrNull ??
        books.firstOrNull;

    return SingleChildScrollView(
      key: const Key('mobile-library-scroll'),
      padding: const EdgeInsets.fromLTRB(20, MoyueSpace.md, 20, 112),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _topBar(t, books.length),
          const SizedBox(height: 12),
          _importEntry(t),
          const SizedBox(height: 12),
          UnifiedLibraryStatusBar(
            state: state,
            prefix: 'mobile-',
            compact: true,
          ),
          if (_showSearch) ...[
            const SizedBox(height: 12),
            TextField(
              key: const Key('mobile-library-search'),
              controller: _search,
              onChanged: state.setQuery,
              decoration: InputDecoration(
                hintText: '搜索书名、作者或标签',
                prefixIcon: const Icon(Icons.search, size: 18),
                suffixIcon: IconButton(
                  tooltip: '清空搜索',
                  onPressed: () {
                    _search.clear();
                    state.setQuery('');
                    setState(() => _showSearch = false);
                  },
                  icon: const Icon(Icons.close, size: 18),
                ),
                isDense: true,
              ),
            ),
          ],
          const SizedBox(height: 14),
          _filterAndViewRow(t, isSpineRack),
          const SizedBox(height: 16),
          if (books.isEmpty)
            MobileSurfaceCard(
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 20),
                child: Column(
                  children: [
                    Icon(Icons.auto_stories_outlined, color: t.muted, size: 28),
                    const SizedBox(height: 8),
                    Text(
                      _filter == UnifiedLibraryFilter.all
                          ? '当前筛选下没有书籍'
                          : '${_filter.label}筛选下没有书籍',
                      style: TextStyle(color: t.muted, fontSize: 14),
                    ),
                  ],
                ),
              ),
            )
          else if (isSpineRack)
            _MobileSpineRackView(
              books: books,
              state: state,
              featured: featured,
              onOpenBook: state.openBook,
            )
          else
            _MobileStaggeredGalleryView(
              books: books,
              state: state,
              onOpenBook: state.openBook,
            ),
        ],
      ),
    );
  }

  Widget _topBar(MoyueThemeTokens t, int count) => Row(
    children: [
      Text(
        '书库',
        style: TextStyle(
          color: t.ink,
          fontSize: 24,
          fontWeight: FontWeight.w900,
          letterSpacing: -0.5,
        ),
      ),
      const SizedBox(width: MoyueSpace.sm),
      Text(
        '$count 本',
        style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
      ),
      const Spacer(),
      IconButton(
        key: const Key('mobile-zlibrary-open'),
        tooltip: 'Z-Library 在线书库',
        constraints: const BoxConstraints(minWidth: 44, minHeight: 44),
        onPressed: () => Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => MobileZLibraryPage(state: state),
          ),
        ),
        icon: const Icon(Icons.travel_explore, size: 21),
      ),
      IconButton(
        key: const Key('mobile-library-search-toggle'),
        tooltip: '搜索书籍',
        constraints: const BoxConstraints(minWidth: 44, minHeight: 44),
        onPressed: () => setState(() => _showSearch = !_showSearch),
        icon: Icon(_showSearch ? Icons.search_off : Icons.search, size: 21),
      ),
    ],
  );

  Widget _importEntry(MoyueThemeTokens t) {
    final radius = BorderRadius.circular(t.editorial ? 16 : 0);
    return Semantics(
      button: true,
      label: '导入本地书籍，支持 EPUB、TXT、PDF、MOBI、AZW3、FB2',
      child: Material(
        color: t.panel,
        borderRadius: radius,
        child: InkWell(
          key: const Key('mobile-import-book'),
          onTap: _importing ? null : _importBook,
          borderRadius: radius,
          child: Container(
            constraints: const BoxConstraints(minHeight: 56),
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
            decoration: BoxDecoration(
              borderRadius: radius,
              border: Border.all(color: t.rule),
            ),
            child: Row(
              children: [
                Container(
                  width: 34,
                  height: 34,
                  decoration: BoxDecoration(
                    color: t.accent.withValues(alpha: .12),
                    borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
                  ),
                  child: Icon(
                    Icons.file_upload_outlined,
                    color: t.accent,
                    size: 19,
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        '导入本地书籍',
                        style: TextStyle(
                          color: t.ink,
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        'EPUB · TXT · PDF · MOBI · AZW3 · FB2',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(color: t.muted, fontSize: 10),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                if (_importing)
                  SizedBox(
                    width: 18,
                    height: 18,
                    child: CircularProgressIndicator(
                      strokeWidth: 2,
                      color: t.accent,
                    ),
                  )
                else
                  Icon(Icons.add_circle_outline, color: t.accent, size: 19),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _filterAndViewRow(MoyueThemeTokens t, bool isSpineRack) => Row(
    children: [
      Expanded(
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: UnifiedLibraryFilterBar(
            selected: _filter,
            prefix: 'mobile-source-',
            onSelected: (filter) => setState(() => _filter = filter),
          ),
        ),
      ),
      const SizedBox(width: 8),
      InkWell(
        key: const Key('mobile-shelf-toggle'),
        onTap: () => state.setShelfViewMode(
          isSpineRack
              ? ShelfViewMode.staggeredGallery
              : ShelfViewMode.spineRack,
        ),
        borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
          decoration: BoxDecoration(
            color: t.panel,
            borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
            border: Border.all(color: t.rule),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                isSpineRack
                    ? Icons.grid_view_rounded
                    : Icons.view_week_outlined,
                size: 15,
                color: t.accent,
              ),
              const SizedBox(width: 5),
              Text(
                isSpineRack ? '错落画廊' : '竖排书脊',
                style: TextStyle(
                  color: t.ink,
                  fontSize: 12,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ],
          ),
        ),
      ),
    ],
  );
}

class _MobileSpineRackView extends StatelessWidget {
  const _MobileSpineRackView({
    required this.books,
    required this.featured,
    required this.onOpenBook,
    required this.state,
  });

  final List<LibraryBook> books;
  final LibraryBook? featured;
  final ValueChanged<LibraryBook>? onOpenBook;
  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Column(
      key: const Key('mobile-spine-rack'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (featured case final book?) ...[
          InkWell(
            key: ValueKey('mobile-book-${book.hash}'),
            onTap: onOpenBook == null ? null : () => onOpenBook!(book),
            child: MobileSurfaceCard(
              padding: const EdgeInsets.all(MoyueSpace.md),
              child: Row(
                children: [
                  SizedBox(
                    width: 80,
                    height: 112,
                    child: MobileBookCover(
                      state: state,
                      book: book,
                      compact: true,
                    ),
                  ),
                  const SizedBox(width: MoyueSpace.md),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          'FOCUS · 主展书封',
                          style: t.mono.copyWith(color: t.accent, fontSize: 10),
                        ),
                        const SizedBox(height: 6),
                        Text(
                          book.title,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: readingTypeface.copyWith(
                            color: t.ink,
                            fontSize: 19,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 4),
                        Text(
                          '${book.author} · ${book.format}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(color: t.muted, fontSize: 12),
                        ),
                        const SizedBox(height: 10),
                        BookCloudActions(state: state, book: book),
                        Row(
                          children: [
                            Expanded(
                              child: LinearProgressIndicator(
                                value: bookProgress(book) == 0
                                    ? 0.04
                                    : bookProgress(book),
                                minHeight: 3,
                                color: t.accent,
                                backgroundColor: t.rule,
                              ),
                            ),
                            const SizedBox(width: 8),
                            Text(
                              '${(bookProgress(book) * 100).round()}%',
                              style: t.mono.copyWith(
                                color: t.muted,
                                letterSpacing: 0,
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 16),
        ],
        Row(
          children: [
            Text('竖排书脊横架', style: t.mono.copyWith(color: t.muted)),
            const Spacer(),
            Text('点击书脊立即阅读', style: TextStyle(color: t.muted, fontSize: 11)),
          ],
        ),
        const SizedBox(height: 10),
        Container(
          decoration: BoxDecoration(
            color: t.editorial ? t.panel : t.console,
            borderRadius: BorderRadius.circular(t.editorial ? 18 : 0),
            border: Border.all(color: t.editorial ? t.rule : t.console),
          ),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.fromLTRB(14, 16, 14, 12),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                for (final (index, book) in books.indexed)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: InkWell(
                      key: ValueKey('mobile-spine-${book.hash}'),
                      onTap: onOpenBook == null
                          ? null
                          : () => onOpenBook!(book),
                      child: Container(
                        width: 48.0 + (index % 3) * 6,
                        height: 176.0 + (index % 3) * 14,
                        clipBehavior: Clip.antiAlias,
                        decoration: BoxDecoration(
                          color: mobileCoverColor(book),
                          borderRadius: t.editorial
                              ? BorderRadius.circular(8)
                              : null,
                          border: t.editorial
                              ? Border.all(
                                  color: featured?.hash == book.hash
                                      ? t.accent
                                      : const Color(0x55ffffff),
                                  width: featured?.hash == book.hash ? 2 : 1,
                                )
                              : Border(
                                  left: const BorderSide(
                                    color: Color(0x66ffffff),
                                  ),
                                  bottom: BorderSide(
                                    color: featured?.hash == book.hash
                                        ? t.accent
                                        : const Color(0xff8d8980),
                                    width: 3,
                                  ),
                                ),
                        ),
                        child: SpineBackdrop(
                          state: state,
                          book: book,
                          fallbackColor: mobileCoverColor(book),
                          imageKey: ValueKey('mobile-spine-cover-${book.hash}'),
                          child: Padding(
                            padding: const EdgeInsets.symmetric(
                              vertical: 12,
                              horizontal: 4,
                            ),
                            child: Column(
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              children: [
                                Expanded(
                                  child: Center(
                                    child: VerticalBookTitle(
                                      title: book.title,
                                      maxChars: 7,
                                      style: const TextStyle(
                                        color: Colors.white,
                                        fontSize: 14,
                                        height: 1.12,
                                      ),
                                    ),
                                  ),
                                ),
                                if (!state.isDemo)
                                  BookCloudActions(
                                    state: state,
                                    book: book,
                                    compact: true,
                                  )
                                else
                                  Text(
                                    (index + 1).toString().padLeft(2, '0'),
                                    style: t.mono.copyWith(
                                      color: Colors.white.withValues(
                                        alpha: .72,
                                      ),
                                      fontSize: 9,
                                      letterSpacing: 0,
                                    ),
                                  ),
                              ],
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
      ],
    );
  }
}

class _MobileStaggeredGalleryView extends StatelessWidget {
  const _MobileStaggeredGalleryView({
    required this.books,
    required this.onOpenBook,
    required this.state,
  });

  final List<LibraryBook> books;
  final ValueChanged<LibraryBook>? onOpenBook;
  final AppState state;

  @override
  Widget build(BuildContext context) {
    final left = <LibraryBook>[];
    final right = <LibraryBook>[];
    for (final (index, book) in books.indexed) {
      if (index.isEven) {
        left.add(book);
      } else {
        right.add(book);
      }
    }

    return Row(
      key: const Key('mobile-staggered-gallery'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: Column(
            children: [
              for (final (i, book) in left.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 20),
                  child: _GalleryBookCard(
                    state: state,
                    book: book,
                    aspectRatio: i.isEven ? 0.72 : 0.78,
                    onTap: onOpenBook == null ? null : () => onOpenBook!(book),
                  ),
                ),
            ],
          ),
        ),
        const SizedBox(width: MoyueSpace.md),
        Expanded(
          child: Column(
            children: [
              const SizedBox(height: MoyueSpace.lg),
              for (final (i, book) in right.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 20),
                  child: _GalleryBookCard(
                    state: state,
                    book: book,
                    aspectRatio: i.isEven ? 0.78 : 0.72,
                    onTap: onOpenBook == null ? null : () => onOpenBook!(book),
                  ),
                ),
            ],
          ),
        ),
      ],
    );
  }
}

class _GalleryBookCard extends StatelessWidget {
  const _GalleryBookCard({
    required this.state,
    required this.book,
    required this.aspectRatio,
    required this.onTap,
  });

  final AppState state;
  final LibraryBook book;
  final double aspectRatio;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final progress = bookProgress(book);
    final placement = unifiedPlacement(state, book);
    return InkWell(
      key: ValueKey('mobile-gallery-${book.hash}'),
      onTap: onTap,
      borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          AspectRatio(
            aspectRatio: aspectRatio,
            child: MobileBookCover(state: state, book: book),
          ),
          const SizedBox(height: 8),
          Text(
            book.title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: t.ink,
              fontSize: 14,
              fontWeight: FontWeight.w700,
            ),
          ),
          const SizedBox(height: 2),
          Row(
            children: [
              Expanded(
                child: Text(
                  book.author.isEmpty ? book.format : book.author,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: t.muted, fontSize: 11),
                ),
              ),
              Text(
                unifiedPlacementLabel(placement),
                key: ValueKey('mobile-cloud-badge-${book.hash}'),
                style: t.mono.copyWith(
                  color: placement == UnifiedBookPlacement.cloudOnly
                      ? t.muted
                      : t.accent,
                  fontSize: 9,
                  letterSpacing: 0,
                ),
              ),
            ],
          ),
          BookCloudActions(state: state, book: book),
          if (progress > 0) ...[
            const SizedBox(height: 5),
            LinearProgressIndicator(
              value: progress,
              minHeight: 2,
              color: t.accent,
              backgroundColor: t.rule,
            ),
          ],
        ],
      ),
    );
  }
}

class _MobileImportException implements Exception {
  const _MobileImportException(this.message);

  final String message;

  @override
  String toString() => message;
}
