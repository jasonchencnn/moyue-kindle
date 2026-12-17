import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/ai_companion.dart';
import '../core/models.dart';
import '../core/reader_tools.dart';
import '../state/app_state.dart';
import '../state/reader_prefs.dart';
import '../theme/moyue_theme.dart';
import 'mobile_reader_tools.dart';
import 'mobile_typography_sheet.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/native_reader_frame.dart';
import '../widgets/page_turn_transition.dart';
import '../widgets/reader_word_canvas.dart';
import '../widgets/reader_search_pane.dart';
import '../widgets/reader_notebook.dart';
import '../widgets/reader_tools.dart';
import '../widgets/reader_ai_companion.dart';
import '../widgets/reader_tts.dart';

/// M03 (immersive reader) + M05 (text selection, highlight, inline annotation,
/// and AI translation toolbar).
class MobileReaderPage extends StatefulWidget {
  const MobileReaderPage({super.key, required this.state});

  final AppState state;

  @override
  State<MobileReaderPage> createState() => _MobileReaderPageState();
}

class _MobileReaderPageState extends State<MobileReaderPage> {
  final _canvasBounds = GlobalKey();
  bool _chromeVisible = false;
  int? _lastPage;
  int? _selectedParagraph;
  bool _showNoteComposer = false;
  bool _showTranslation = false;
  String? _noteError;
  bool _showHighlightPalette = false;
  ReaderHighlight _lastHighlight = ReaderHighlight.yellow;
  bool _showRuler = false;
  double _rulerPosition = .48;
  bool _showAutoCapsule = false;
  bool _autoTurning = false;
  int _autoSeconds = 10;
  Timer? _autoTimer;
  late final AppLifecycleListener _lifecycle;

  late final TextEditingController _noteController = TextEditingController(
    text: widget.state.noteDraft,
  );
  late final TextEditingController _translationController =
      TextEditingController(text: widget.state.translationDraft);

  AppState get state => widget.state;

  @override
  void initState() {
    super.initState();
    _lifecycle = AppLifecycleListener(
      onPause: _pauseAutoTurn,
      onHide: _pauseAutoTurn,
    );
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    _autoTimer?.cancel();
    _noteController.dispose();
    _translationController.dispose();
    super.dispose();
  }

  void _selectParagraph(int index, {bool openNote = false}) {
    setState(() {
      _selectedParagraph = index;
      _showHighlightPalette = false;
      _chromeVisible = false;
      _noteError = null;
      if (openNote) {
        _showNoteComposer = true;
        _showTranslation = false;
      }
    });
  }

  void _clearSelection() {
    setState(() {
      _selectedParagraph = null;
      _showHighlightPalette = false;
      _showNoteComposer = false;
      _showTranslation = false;
      _noteError = null;
    });
  }

  ReaderNote? _highlightFor(ReaderFrame frame, String? passage) => state
      .highlightsAt(frame.position.xpointer)
      .where((note) => note.text == passage)
      .lastOrNull;

  void _setAutoRunning(bool running) {
    _autoTimer?.cancel();
    setState(() {
      _autoTimer = running
          ? Timer.periodic(Duration(seconds: _autoSeconds), _autoTurn)
          : null;
      if (running) _showAutoCapsule = true;
    });
  }

  void _pauseAutoTurn() {
    if (mounted && _autoTimer != null) _setAutoRunning(false);
  }

  Future<void> _autoTurn(Timer timer) async {
    if (!mounted ||
        _autoTurning ||
        state.busy ||
        state.tts.active ||
        _selectedParagraph != null ||
        ModalRoute.isCurrentOf(context) != true) {
      return;
    }
    final position = state.position;
    if (position == null || position.page + 1 >= position.pageCount) {
      _pauseAutoTurn();
      return;
    }
    _autoTurning = true;
    try {
      await state.turnPage(1);
      final current = state.position;
      if (current != null &&
          (state.error != null || current.page + 1 >= current.pageCount)) {
        _pauseAutoTurn();
      }
    } finally {
      _autoTurning = false;
    }
  }

  void _openAutoSettings() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (context) => StatefulBuilder(
        builder: (context, setSheetState) => ReaderToolSheet(
          title: '翻页与阅读标尺',
          children: [
            const Text('翻页动画'),
            const SizedBox(height: 8),
            Wrap(
              key: const Key('mobile-page-turn-selector'),
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final mode in PageTurnAnimation.values)
                  ChoiceChip(
                    key: ValueKey('mobile-page-turn-${mode.name}'),
                    label: Text(mode.label),
                    selected: state.pageTurnAnimation == mode,
                    onSelected: (_) {
                      state.setPageTurnAnimation(mode);
                      setSheetState(() {});
                    },
                  ),
              ],
            ),
            const SizedBox(height: 12),
            SwitchListTile(
              key: const Key('reader-auto-switch'),
              contentPadding: EdgeInsets.zero,
              title: const Text('自动翻页'),
              value: _autoTimer != null,
              onChanged: (enabled) {
                _setAutoRunning(enabled);
                setSheetState(() {});
              },
            ),
            Text('每 $_autoSeconds 秒翻页'),
            Slider(
              key: const Key('reader-auto-interval'),
              min: 3,
              max: 30,
              divisions: 27,
              value: _autoSeconds.toDouble(),
              onChanged: (value) {
                _autoSeconds = value.round();
                if (_autoTimer != null) {
                  _setAutoRunning(true);
                } else {
                  setState(() {});
                }
                setSheetState(() {});
              },
            ),
            SwitchListTile(
              key: const Key('mobile-ruler-switch'),
              contentPadding: EdgeInsets.zero,
              title: const Text('阅读标尺'),
              value: _showRuler,
              onChanged: (enabled) {
                setState(() => _showRuler = enabled);
                setSheetState(() {});
              },
            ),
            if (_showRuler)
              Slider(
                value: _rulerPosition,
                semanticFormatterCallback: (value) =>
                    '标尺位置 ${(value * 100).round()}%',
                onChanged: (value) {
                  setState(() => _rulerPosition = value);
                  setSheetState(() {});
                },
              ),
          ],
        ),
      ),
    );
  }

  Widget _autoCapsule(MoyueThemeTokens t) => Material(
    key: const Key('mobile-auto-capsule'),
    color: t.console,
    borderRadius: BorderRadius.circular(22),
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        IconButton(
          key: const Key('reader-auto-pause'),
          tooltip: _autoTimer == null ? '继续自动翻页' : '暂停自动翻页',
          color: t.onConsole,
          onPressed: () => _setAutoRunning(_autoTimer == null),
          icon: Icon(_autoTimer == null ? Icons.play_arrow : Icons.pause),
        ),
        TextButton(
          key: const Key('reader-auto-speed'),
          onPressed: _openAutoSettings,
          style: TextButton.styleFrom(foregroundColor: t.onConsole),
          child: Text('$_autoSeconds 秒'),
        ),
        IconButton(
          tooltip: '关闭自动翻页控制',
          color: t.onConsole,
          onPressed: () {
            _setAutoRunning(false);
            setState(() => _showAutoCapsule = false);
          },
          icon: const Icon(Icons.close, size: 17),
        ),
      ],
    ),
  );

  Future<void> _saveNote(String selectedText) async {
    final text = _noteController.text.trim();
    if (text.isEmpty) return;
    state.setNoteDraft(_noteController.text);
    setState(() => _noteError = null);
    final frame = state.frame!;
    final highlight = _highlightFor(
      frame,
      frame.text == null ? null : selectedText,
    );
    await state.addNote(text, highlight: highlight);
    if (!mounted) return;
    final saveError = state.error;
    if (saveError != null) {
      setState(() => _noteError = saveError);
      return;
    }
    _noteController.clear();
    setState(() {
      _noteError = null;
      _showNoteComposer = false;
    });
  }

  void _openTranslation(String selectedText) {
    final fallbackText = selectedText.isNotEmpty
        ? selectedText
        : (state.activeBook?.title ?? '');
    final seed = _translationController.text.trim().isNotEmpty
        ? _translationController.text
        : (state.isDemo ? 'The boundary of light' : fallbackText);
    _translationController.text = seed;
    state.setTranslationDraft(seed);
    state.translate();
    setState(() {
      _showTranslation = true;
      _showNoteComposer = false;
      _noteError = null;
    });
  }

  void _openTts() {
    _pauseAutoTurn();
    final tts = state.tts;
    unawaited(tts.loadVoices());
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (sheetContext) => ReaderToolSheet(
        title: '系统朗读',
        children: [
          ReaderTtsControls(
            key: const Key('mobile-tts-panel'),
            controller: tts,
            onClose: () {
              tts.dismiss();
              Navigator.pop(sheetContext);
            },
          ),
        ],
      ),
    );
  }

  void _openCompanion([String? selected, String? anchor]) {
    final frame = state.frame;
    final source = frame == null || selected == null || selected.trim().isEmpty
        ? null
        : state.companionContext(
            selectedFrame: frame,
            selection: AiCitation(
              frame.position.page,
              anchor ?? frame.position.xpointer,
              selected,
            ),
          );
    unawaited(showReaderAiCompanion(context, state, source: source));
  }

  Widget _ttsCapsule(MoyueThemeTokens t) => ActionChip(
    key: const Key('mobile-tts-capsule'),
    backgroundColor: t.console,
    avatar: Icon(
      state.tts.playing ? Icons.graphic_eq : Icons.pause,
      size: 16,
      color: t.onConsole,
    ),
    label: Text(
      state.tts.isSilent ? '静默朗读' : '朗读',
      style: TextStyle(color: t.onConsole),
    ),
    onPressed: _openTts,
  );

  void _openTocSheet() {
    showModalBottomSheet<void>(
      context: context,
      builder: (sheetContext) => SafeArea(
        top: false,
        child: DefaultTabController(
          length: 5,
          child: SizedBox(
            height: 360,
            child: Column(
              children: [
                const TabBar(
                  tabs: [
                    Tab(text: '目录'),
                    Tab(text: '书签'),
                    Tab(text: '笔记'),
                    Tab(text: '搜索'),
                    Tab(key: Key('mobile-ai-drawer'), text: 'AI 伴读'),
                  ],
                ),
                Expanded(
                  child: TabBarView(
                    children: [
                      ListView(
                        children: [
                          if (state.toc.isEmpty)
                            const ListTile(title: Text('暂无目录')),
                          for (final entry in state.toc)
                            ListTile(
                              title: Text(entry.title),
                              trailing: Text('${entry.page + 1}'),
                              contentPadding: EdgeInsets.only(
                                left: 16 + entry.level.clamp(0, 4) * 8,
                                right: 16,
                              ),
                              onTap: () {
                                Navigator.pop(sheetContext);
                                unawaited(state.goToChapter(entry));
                              },
                            ),
                        ],
                      ),
                      _savedBookmarks(sheetContext),
                      ReaderNotebook(
                        state: state,
                        onJump: (anchor) {
                          Navigator.pop(sheetContext);
                          unawaited(state.goToAnchor(anchor));
                        },
                      ),
                      ReaderSearchPane(
                        state: state,
                        onResult: (result) {
                          Navigator.pop(sheetContext);
                          unawaited(state.openSearchResult(result));
                        },
                      ),
                      Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 14),
                        child: ListenableBuilder(
                          listenable: state,
                          builder: (_, _) => ReaderAiCompanion(
                            state: state,
                            onJump: (book, citation) {
                              Navigator.pop(sheetContext);
                              unawaited(
                                state.jumpToCompanionCitation(book, citation),
                              );
                            },
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _savedBookmarks(BuildContext sheetContext) {
    final notes = state.notes.where((note) => note.kind == 'bookmark');
    return ListView(
      children: [
        if (notes.isEmpty) const ListTile(title: Text('暂无书签')),
        for (final (index, note) in notes.indexed)
          ListTile(
            leading: const Icon(Icons.bookmark),
            title: Text('书签 ${index + 1}'),
            onTap: note.xpointer0 == null
                ? null
                : () {
                    Navigator.pop(sheetContext);
                    unawaited(state.goToAnchor(note.xpointer0!));
                  },
          ),
      ],
    );
  }

  void _handleCanvasTap(Offset local, double width) {
    if (_selectedParagraph != null) {
      _clearSelection();
      return;
    }
    final third = width / 3;
    final dx = local.dx;
    if (dx < third) {
      unawaited(state.turnPage(-1));
    } else if (dx >= third * 2) {
      unawaited(state.turnPage(1));
    } else {
      setState(() => _chromeVisible = !_chromeVisible);
    }
  }

  bool _handleWordTap(Offset position) {
    final box = _canvasBounds.currentContext?.findRenderObject() as RenderBox?;
    if (box == null) return false;
    final local = box.globalToLocal(position);
    final center = box.size.center(Offset.zero);
    if ((local.dx - center.dx).abs() > box.size.width / 6 ||
        (position.dy - MediaQuery.sizeOf(context).height / 2).abs() > 32) {
      return false;
    }
    _handleCanvasTap(local, box.size.width);
    return true;
  }

  void _handleEmptyTap(Offset position) {
    final box = _canvasBounds.currentContext?.findRenderObject() as RenderBox?;
    if (box != null) {
      _handleCanvasTap(box.globalToLocal(position), box.size.width);
    }
  }

  void _handleSwipe(DragEndDetails details) {
    if (_selectedParagraph != null) return;
    final velocity = details.primaryVelocity ?? 0;
    if (velocity < -200) {
      unawaited(state.turnPage(1));
    } else if (velocity > 200) {
      unawaited(state.turnPage(-1));
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final book = state.activeBook;
    final position = state.position;
    final frame = state.frame;
    if (book == null || position == null || frame == null) {
      return const SizedBox.shrink();
    }
    if (_lastPage != null && _lastPage != position.page) {
      _selectedParagraph = null;
      _showHighlightPalette = false;
      _showNoteComposer = false;
      _showTranslation = false;
      _noteError = null;
    }
    _lastPage = position.page;

    final chapter = state.toc
        .where((entry) => entry.page <= position.page)
        .lastOrNull;
    final paragraphs = (frame.text ?? '')
        .split('\n\n')
        .map((s) => s.trim())
        .where((s) => s.isNotEmpty)
        .toList();
    final isNativeFrame = frame.pixels != null;
    final pageNotes = state.notes
        .where(
          (note) =>
              note.xpointer0 == position.xpointer &&
              note.kind != 'bookmark' &&
              note.note.isNotEmpty,
        )
        .toList();
    final horizontalPadding = (state.margin * 0.65).clamp(16.0, 48.0);
    final selectedIndex = _selectedParagraph ?? 0;
    final selectedText =
        !isNativeFrame &&
            selectedIndex >= 0 &&
            selectedIndex < paragraphs.length
        ? paragraphs[selectedIndex]
        : (chapter?.title ?? book.title);
    final hasAnnotationDock =
        _selectedParagraph != null || pageNotes.isNotEmpty;
    final readerBannerError = !_showNoteComposer ? state.error : null;

    return ColoredBox(
      key: const Key('mobile-reader-page'),
      color: state.paper.surface,
      child: SafeArea(
        child: LayoutBuilder(
          builder: (context, constraints) => Stack(
            children: [
              Positioned.fill(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    _subtleHeader(t, book, chapter),
                    if (readerBannerError != null)
                      _readerErrorBanner(t, readerBannerError),
                    Expanded(
                      child: SizedBox.expand(
                        key: _canvasBounds,
                        child: GestureDetector(
                          key: const Key('mobile-reader-canvas'),
                          behavior: HitTestBehavior.translucent,
                          onTapUp: (details) => _handleCanvasTap(
                            details.localPosition,
                            constraints.maxWidth,
                          ),
                          onHorizontalDragEnd: _handleSwipe,
                          child: PageTurnTransition(
                            key: const Key('mobile-page-turn-transition'),
                            pageKey: '${book.hash}:${position.page}',
                            pageIndex: position.page,
                            mode: state.pageTurnAnimation,
                            paperColor: state.paper.surface,
                            child: isNativeFrame
                                ? _nativeFrameBody(
                                    t: t,
                                    frame: frame,
                                    horizontalPadding: horizontalPadding,
                                  )
                                : _textFrameBody(
                                    t: t,
                                    position: position,
                                    chapter: chapter,
                                    paragraphs: paragraphs,
                                    horizontalPadding: horizontalPadding,
                                  ),
                          ),
                        ),
                      ),
                    ),
                    if (hasAnnotationDock)
                      _pageAnnotationDock(
                        t: t,
                        maxHeight: math.max(
                          180.0,
                          constraints.maxHeight * 0.48,
                        ),
                        horizontalPadding: horizontalPadding,
                        selectedText: selectedText,
                        pageNotes: pageNotes,
                      ),
                    _bottomMicroProgress(t, position, chapter),
                  ],
                ),
              ),
              if (state.readerBrightness < 1)
                Positioned.fill(
                  child: IgnorePointer(
                    child: ColoredBox(
                      key: const Key('reader-brightness-mask'),
                      color: Colors.black.withValues(
                        alpha: 1 - state.readerBrightness,
                      ),
                    ),
                  ),
                ),
              if (_showRuler)
                Positioned.fill(
                  child: ReadingRuler(fraction: _rulerPosition, tint: t.accent),
                ),
              if (!_chromeVisible && _selectedParagraph == null) ...[
                Positioned(
                  left: 0,
                  top: 52,
                  bottom: 52,
                  width: 44,
                  child: GestureDetector(
                    key: const Key('mobile-reader-prev-zone'),
                    behavior: HitTestBehavior.translucent,
                    onTap: () => unawaited(state.turnPage(-1)),
                    onHorizontalDragEnd: _handleSwipe,
                  ),
                ),
                Positioned(
                  right: 0,
                  top: 52,
                  bottom: 52,
                  width: 44,
                  child: GestureDetector(
                    key: const Key('mobile-reader-next-zone'),
                    behavior: HitTestBehavior.translucent,
                    onTap: () => unawaited(state.turnPage(1)),
                    onHorizontalDragEnd: _handleSwipe,
                  ),
                ),
              ],
              if (_chromeVisible) ...[
                Positioned(
                  top: 0,
                  left: 0,
                  right: 0,
                  child: _topChromeBar(t, book, chapter),
                ),
                Positioned(
                  bottom: 0,
                  left: 0,
                  right: 0,
                  child: _bottomChromeBar(t),
                ),
              ],
              if (state.tts.active)
                Positioned(
                  right: 10,
                  bottom: _chromeVisible ? 72 : 60,
                  child: _ttsCapsule(t),
                ),
              if (_showAutoCapsule &&
                  !state.tts.active &&
                  _selectedParagraph == null)
                Positioned(
                  right: 10,
                  bottom: _chromeVisible ? 72 : 60,
                  child: _autoCapsule(t),
                ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _readerErrorBanner(MoyueThemeTokens t, String message) => Container(
    key: const Key('mobile-reader-error-banner'),
    margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
    decoration: BoxDecoration(
      color: t.editorial ? Colors.white.withValues(alpha: .94) : t.console,
      borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
      border: Border.all(color: t.accent),
    ),
    child: Row(
      children: [
        Icon(Icons.error_outline, size: 16, color: t.accent),
        const SizedBox(width: 8),
        Expanded(
          child: Text(
            message,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: t.editorial ? t.ink : t.onConsole,
              fontSize: 12,
            ),
          ),
        ),
        IconButton(
          tooltip: '关闭提示',
          visualDensity: VisualDensity.compact,
          constraints: const BoxConstraints(minWidth: 28, minHeight: 28),
          color: t.editorial ? t.muted : t.onConsole,
          onPressed: state.dismissError,
          icon: const Icon(Icons.close, size: 15),
        ),
      ],
    ),
  );

  Widget _nativeFrameBody({
    required MoyueThemeTokens t,
    required ReaderFrame frame,
    required double horizontalPadding,
  }) {
    final color =
        ReaderHighlight.parse(_highlightFor(frame, null)?.color) ??
        (_selectedParagraph != null ? t.accent : null);
    return GestureDetector(
      key: const Key('mobile-reader-native-page'),
      behavior: HitTestBehavior.translucent,
      onLongPress: () => _selectParagraph(0),
      child: SizedBox.expand(
        child: Padding(
          padding: EdgeInsets.symmetric(
            horizontal: horizontalPadding * 0.5,
            vertical: 6,
          ),
          child: DecoratedBox(
            decoration: color != null
                ? BoxDecoration(
                    border: Border.all(color: color, width: 1.5),
                    borderRadius: t.editorial
                        ? BorderRadius.circular(10)
                        : null,
                  )
                : const BoxDecoration(),
            child: ReaderViewport(
              state: state,
              child: ReaderBitmapPage(
                state: state,
                frame: frame,
                filter: state.paper.nativeColorFilter,
                onEmptyTap: _handleEmptyTap,
                onEmptyLongPress: () => _selectParagraph(0),
                onCompanion: _openCompanion,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _textFrameBody({
    required MoyueThemeTokens t,
    required ReaderPosition position,
    required ReaderTocEntry? chapter,
    required List<String> paragraphs,
    required double horizontalPadding,
  }) => SingleChildScrollView(
    key: ValueKey('mobile-page-${position.page}'),
    padding: EdgeInsets.fromLTRB(horizontalPadding, 10, horizontalPadding, 24),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (chapter != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 18),
            child: Visibility.maintain(
              visible: !_chromeVisible,
              child: Text(
                chapter.title,
                style: readingTypeface.copyWith(
                  color: state.paper.ink,
                  fontSize: state.fontSize + 6,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
          ),
        ..._paragraphs(t, paragraphs),
      ],
    ),
  );

  /// Shared page-level M05 dock used by both text frames and native RGBA frames.
  Widget _pageAnnotationDock({
    required MoyueThemeTokens t,
    required double maxHeight,
    required double horizontalPadding,
    required String selectedText,
    required List<ReaderNote> pageNotes,
  }) => ConstrainedBox(
    key: const Key('mobile-annotation-dock'),
    constraints: BoxConstraints(maxHeight: maxHeight),
    child: SingleChildScrollView(
      padding: EdgeInsets.fromLTRB(horizontalPadding, 6, horizontalPadding, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          if (_selectedParagraph != null) ...[
            _selectionToolbar(t: t, paragraph: selectedText),
            if (_showHighlightPalette)
              HighlightPalette(
                selected: _highlightFor(
                  state.frame!,
                  state.frame!.text == null ? null : selectedText,
                )?.color,
                onSelected: (color) {
                  _lastHighlight = color;
                  unawaited(
                    state.setHighlight(state.frame!, selectedText, color),
                  );
                  setState(() => _showHighlightPalette = false);
                },
              ),
            if (_showNoteComposer) ...[
              const SizedBox(height: 10),
              _inlineNoteComposer(t, selectedText),
            ],
            if (_showTranslation) ...[
              const SizedBox(height: 10),
              _inlineTranslationCard(t),
            ],
          ],
          if (pageNotes.isNotEmpty) ...[
            if (_selectedParagraph != null) const SizedBox(height: 8),
            _savedPageNotes(t, pageNotes),
          ],
        ],
      ),
    ),
  );

  Widget _subtleHeader(
    MoyueThemeTokens t,
    LibraryBook book,
    ReaderTocEntry? chapter,
  ) => Padding(
    padding: const EdgeInsets.fromLTRB(20, 8, 20, 4),
    child: Row(
      children: [
        Expanded(
          child: Text(
            chapter != null ? '${book.title} · ${chapter.title}' : book.title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: t.mono.copyWith(
              color: state.paper.ink.withValues(alpha: .52),
              fontSize: 10,
              letterSpacing: 0.4,
            ),
          ),
        ),
        const SizedBox(width: 8),
        Text(
          '${(state.position!.fraction * 100).round()}%',
          style: t.mono.copyWith(
            color: state.paper.ink.withValues(alpha: .52),
            fontSize: 10,
          ),
        ),
      ],
    ),
  );

  List<Widget> _paragraphs(MoyueThemeTokens t, List<String> paragraphs) {
    final source = state.frame?.text ?? '';
    var offset = 0;
    final widgets = <Widget>[];
    for (final (index, text) in paragraphs.indexed) {
      final start = source.indexOf(text, offset);
      widgets.add(
        _paragraphBlock(t: t, index: index, text: text, offset: start),
      );
      widgets.add(const SizedBox(height: 16));
      offset = start + text.length;
    }
    return widgets;
  }

  Widget _paragraphBlock({
    required MoyueThemeTokens t,
    required int index,
    required String text,
    required int offset,
  }) {
    final selected = _selectedParagraph == index;
    final savedColor = ReaderHighlight.parse(
      _highlightFor(state.frame!, text)?.color,
    );
    final activeHighlight = selected || savedColor != null;
    final highlightColor = (savedColor ?? t.accent).withValues(
      alpha: savedColor == null ? .18 : .38,
    );

    final textStyle = readingTypeface.copyWith(
      fontFamily: state.fontFace,
      color: state.paper.ink,
      fontSize: state.fontSize,
      height: state.lineHeight,
    );
    return GestureDetector(
      key: ValueKey('mobile-reader-paragraph-$index'),
      onLongPress: () => _selectParagraph(index),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 140),
        padding: activeHighlight
            ? const EdgeInsets.fromLTRB(10, 8, 8, 8)
            : EdgeInsets.zero,
        decoration: activeHighlight
            ? BoxDecoration(
                color: highlightColor,
                borderRadius: t.editorial ? BorderRadius.circular(10) : null,
                border: t.editorial
                    ? Border.all(color: t.accent.withValues(alpha: .32))
                    : Border(left: BorderSide(color: t.accent, width: 3)),
              )
            : null,
        child: ReaderWordCanvas(
          state: state,
          frame: state.frame!,
          text: text,
          textOffset: offset,
          textStyle: textStyle,
          keepLongPress: true,
          onWordTap: _handleWordTap,
          onEmptyTap: _handleEmptyTap,
          onCompanion: _openCompanion,
          child: Text(text, style: textStyle),
        ),
      ),
    );
  }

  /// M05 floating obsidian selection toolbar.
  Widget _selectionToolbar({
    required MoyueThemeTokens t,
    required String paragraph,
  }) {
    final frame = state.frame!;
    final mark = _highlightFor(frame, frame.text == null ? null : paragraph);
    final isHighlighted = mark != null;
    const toolbarBg = Color(0xff09090b);
    const toolbarFg = Color(0xfff5f4f0);
    return Align(
      alignment: Alignment.centerLeft,
      child: Container(
        key: const Key('mobile-selection-toolbar'),
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
        decoration: BoxDecoration(
          color: toolbarBg,
          borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
          border: Border.all(color: const Color(0xff2d2d32)),
          boxShadow: const [
            BoxShadow(
              color: Color(0x33000000),
              offset: Offset(0, 8),
              blurRadius: 18,
            ),
          ],
        ),
        child: Row(
          children: [
            Expanded(
              child: _toolbarButton(
                key: const Key('mobile-tool-highlight'),
                icon: Icons.border_color_rounded,
                label: isHighlighted ? '已高亮' : '高亮',
                accent: ReaderHighlight.parse(mark?.color) ?? toolbarFg,
                onTap: () => unawaited(
                  state.setHighlight(
                    frame,
                    paragraph,
                    isHighlighted ? null : _lastHighlight,
                  ),
                ),
              ),
            ),
            IconButton(
              key: const Key('mobile-highlight-palette'),
              tooltip: '五色高亮',
              color: toolbarFg,
              visualDensity: VisualDensity.compact,
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              icon: const Icon(Icons.keyboard_arrow_down, size: 18),
              onPressed: () => setState(
                () => _showHighlightPalette = !_showHighlightPalette,
              ),
            ),
            _toolbarDivider(),
            Expanded(
              child: _toolbarButton(
                key: const Key('mobile-tool-annotate'),
                icon: Icons.edit_note_rounded,
                label: '写批注',
                accent: _showNoteComposer ? t.accent : toolbarFg,
                onTap: () => setState(() {
                  _showNoteComposer = !_showNoteComposer;
                  _showTranslation = false;
                }),
              ),
            ),
            _toolbarDivider(),
            Expanded(
              child: _toolbarButton(
                key: const Key('mobile-tool-translate'),
                icon: Icons.translate_rounded,
                label: 'AI 翻译',
                accent: _showTranslation ? t.accent : toolbarFg,
                onTap: () => _openTranslation(paragraph),
              ),
            ),
            _toolbarDivider(),
            IconButton(
              key: const Key('mobile-tool-companion'),
              tooltip: 'AI 伴读',
              color: toolbarFg,
              visualDensity: VisualDensity.compact,
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              onPressed: () => _openCompanion(
                frame.text == null ? readerPageText(frame) : paragraph,
              ),
              icon: const Icon(Icons.auto_awesome_outlined, size: 17),
            ),
            IconButton(
              key: const Key('mobile-tool-close'),
              tooltip: '取消选区',
              color: toolbarFg.withValues(alpha: .72),
              visualDensity: VisualDensity.compact,
              constraints: const BoxConstraints(minWidth: 32, minHeight: 32),
              onPressed: _clearSelection,
              icon: const Icon(Icons.close, size: 16),
            ),
          ],
        ),
      ),
    );
  }

  Widget _toolbarButton({
    required Key key,
    required IconData icon,
    required String label,
    required Color accent,
    required VoidCallback onTap,
  }) => InkWell(
    key: key,
    onTap: onTap,
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 3, vertical: 9),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 15, color: accent),
          const SizedBox(width: 5),
          Flexible(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: accent,
                fontSize: 12,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ],
      ),
    ),
  );

  Widget _toolbarDivider() =>
      Container(width: 1, height: 16, color: const Color(0xff2c2c30));

  Widget _inlineNoteComposer(MoyueThemeTokens t, String selectedText) {
    final composerError = _noteError ?? state.error;
    return Container(
      key: const Key('mobile-inline-note-composer'),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: t.editorial ? Colors.white.withValues(alpha: .94) : t.console,
        borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
        border: Border.all(
          color: t.editorial ? t.rule : const Color(0xff2e2e32),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('行内批注', style: t.mono.copyWith(color: t.accent, fontSize: 10)),
          const SizedBox(height: 8),
          TextField(
            key: const Key('mobile-note-input'),
            controller: _noteController,
            onChanged: state.setNoteDraft,
            minLines: 2,
            maxLines: 4,
            style: TextStyle(
              color: t.editorial ? t.ink : t.onConsole,
              fontSize: 14,
            ),
            decoration: InputDecoration(
              hintText: '写下此刻的想法...',
              hintStyle: TextStyle(
                color: (t.editorial ? t.muted : t.onConsole).withValues(
                  alpha: .55,
                ),
              ),
              isDense: true,
            ),
          ),
          if (composerError != null) ...[
            const SizedBox(height: 8),
            Container(
              key: const Key('mobile-note-error'),
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
              decoration: BoxDecoration(
                color: t.accent.withValues(alpha: t.editorial ? .10 : .18),
                borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
                border: Border.all(color: t.accent),
              ),
              child: Row(
                children: [
                  Icon(Icons.error_outline, size: 15, color: t.accent),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(
                      composerError,
                      style: TextStyle(
                        color: t.editorial ? t.ink : t.onConsole,
                        fontSize: 12,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
          const SizedBox(height: 10),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton(
                onPressed: () {
                  if (state.error != null) state.dismissError();
                  setState(() {
                    _noteError = null;
                    _showNoteComposer = false;
                  });
                },
                style: TextButton.styleFrom(
                  foregroundColor: t.editorial ? t.muted : t.onConsole,
                ),
                child: const Text('取消'),
              ),
              const SizedBox(width: 8),
              FilledButton(
                key: const Key('mobile-note-save'),
                onPressed: state.busy ? null : () => _saveNote(selectedText),
                child: const Text('保存批注'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _inlineTranslationCard(MoyueThemeTokens t) => Container(
    key: const Key('mobile-translation-card'),
    padding: const EdgeInsets.all(12),
    decoration: BoxDecoration(
      color: t.editorial ? Colors.white.withValues(alpha: .94) : t.console,
      borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
      border: Border.all(color: t.editorial ? t.rule : const Color(0xff2e2e32)),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(Icons.auto_awesome, size: 14, color: t.accent),
            const SizedBox(width: 6),
            Text(
              'AI 翻译',
              style: t.mono.copyWith(color: t.accent, fontSize: 10),
            ),
            const Spacer(),
            Text(
              'EN → ZH',
              style: t.mono.copyWith(
                color: (t.editorial ? t.muted : t.onConsole).withValues(
                  alpha: .68,
                ),
                fontSize: 10,
              ),
            ),
          ],
        ),
        const SizedBox(height: 8),
        Text(
          _translationController.text,
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            color: (t.editorial ? t.muted : t.onConsole).withValues(alpha: .72),
            fontSize: 12,
          ),
        ),
        const SizedBox(height: 6),
        Text(
          state.translationResult.isEmpty
              ? '翻译准备中...'
              : state.translationResult,
          style: readingTypeface.copyWith(
            color: t.editorial ? t.ink : t.onConsole,
            fontSize: 15,
            fontWeight: FontWeight.w600,
          ),
        ),
      ],
    ),
  );

  Widget _savedPageNotes(MoyueThemeTokens t, List<ReaderNote> pageNotes) =>
      Container(
        key: const Key('mobile-saved-notes'),
        margin: const EdgeInsets.only(top: 6),
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: state.paper.ink.withValues(alpha: .06),
          borderRadius: t.editorial ? BorderRadius.circular(14) : null,
          border: t.editorial
              ? Border.all(color: t.accent.withValues(alpha: .32))
              : Border(left: BorderSide(color: t.accent, width: 2.5)),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '本页批注 · ${pageNotes.length}',
              style: t.mono.copyWith(color: t.accent, fontSize: 10),
            ),
            const SizedBox(height: 6),
            for (final note in pageNotes)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: Text(
                        note.note,
                        style: readingTypeface.copyWith(
                          color: state.paper.ink,
                          fontSize: 14,
                          height: 1.5,
                        ),
                      ),
                    ),
                    IconButton(
                      tooltip: '删除批注',
                      visualDensity: VisualDensity.compact,
                      constraints: const BoxConstraints(
                        minWidth: 30,
                        minHeight: 30,
                      ),
                      color: state.paper.ink.withValues(alpha: .6),
                      onPressed: state.busy
                          ? null
                          : () => unawaited(state.deleteNote(note)),
                      icon: const Icon(Icons.delete_outline, size: 16),
                    ),
                  ],
                ),
              ),
          ],
        ),
      );

  Widget _bottomMicroProgress(
    MoyueThemeTokens t,
    ReaderPosition position,
    ReaderTocEntry? chapter,
  ) => Padding(
    padding: const EdgeInsets.fromLTRB(20, 4, 20, 8),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (!t.editorial)
          SizedBox(
            height: 14,
            width: double.infinity,
            child: CustomPaint(
              painter: _MicroTickProgressPainter(
                fraction: position.fraction,
                tickColor: state.paper.ink.withValues(alpha: .24),
                accent: t.accent,
              ),
            ),
          )
        else
          ClipRRect(
            borderRadius: BorderRadius.circular(999),
            child: LinearProgressIndicator(
              value: position.fraction.clamp(0.0, 1.0),
              minHeight: 3,
              color: t.accent,
              backgroundColor: state.paper.ink.withValues(alpha: .14),
            ),
          ),
        const SizedBox(height: 4),
        Row(
          children: [
            Expanded(
              child: Text(
                chapter?.title ?? '正文',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: t.mono.copyWith(
                  color: state.paper.ink.withValues(alpha: .55),
                  fontSize: 10,
                  letterSpacing: 0,
                ),
              ),
            ),
            Text(
              '${(position.page + 1).toString().padLeft(2, '0')} / ${position.pageCount}',
              key: const Key('mobile-reader-page-indicator'),
              style: t.mono.copyWith(
                color: state.paper.ink.withValues(alpha: .72),
                fontSize: 10,
              ),
            ),
          ],
        ),
      ],
    ),
  );

  Widget _topChromeBar(
    MoyueThemeTokens t,
    LibraryBook book,
    ReaderTocEntry? chapter,
  ) {
    final bg = t.editorial ? Colors.white.withValues(alpha: .94) : t.console;
    final fg = t.editorial ? t.ink : t.onConsole;
    return Material(
      key: const Key('mobile-reader-topbar'),
      color: bg,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
        decoration: BoxDecoration(
          border: Border(
            bottom: BorderSide(
              color: t.editorial ? t.rule : const Color(0xff27272a),
            ),
          ),
        ),
        child: Row(
          children: [
            IconButton(
              key: const Key('mobile-reader-back'),
              tooltip: '返回书库',
              color: fg,
              onPressed: () => unawaited(state.closeBook()),
              icon: const Icon(Icons.arrow_back_rounded),
            ),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    book.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      color: fg,
                      fontSize: 15,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  if (chapter != null)
                    Text(
                      chapter.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: fg.withValues(alpha: .65),
                        fontSize: 11,
                      ),
                    ),
                ],
              ),
            ),
            KeyedSubtree(
              key: const Key('mobile-action-notes'),
              child: IconButton(
                key: const Key('mobile-reader-annotate-btn'),
                tooltip: '划词批注',
                color: t.accent,
                onPressed: () => _selectParagraph(0),
                icon: const Icon(Icons.border_color_outlined, size: 20),
              ),
            ),
            ReaderBookmarkButton(state: state, color: fg),
            if (!state.isDemo) ReaderCloudMenu(state: state, color: fg),
            IconButton(
              key: const Key('mobile-reader-toc-btn'),
              tooltip: '目录',
              color: fg,
              onPressed: _openTocSheet,
              icon: const Icon(Icons.format_list_bulleted_rounded, size: 21),
            ),
          ],
        ),
      ),
    );
  }

  Widget _bottomChromeBar(MoyueThemeTokens t) {
    final bg = t.editorial ? Colors.white.withValues(alpha: .94) : t.console;
    final fg = t.editorial ? t.ink : t.onConsole;
    return Material(
      key: const Key('mobile-reader-bottombar'),
      color: bg,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 5, horizontal: 4),
        child: Row(
          children: [
            for (final (key, icon, label, action)
                in <(String, IconData, String, VoidCallback)>[
                  ('toc', Icons.list_alt_rounded, '目录笔记', _openTocSheet),
                  (
                    'light',
                    Icons.brightness_6_outlined,
                    '主题亮度',
                    () => showReaderLightSheet(context, state),
                  ),
                  (
                    'progress',
                    Icons.timelapse_outlined,
                    '阅读进度',
                    () => showReaderProgressSheet(context, state),
                  ),
                  (
                    'typography',
                    Icons.text_fields_rounded,
                    '排版字号',
                    () => showMobileTypographySheet(context, state),
                  ),
                  (
                    'auto',
                    Icons.auto_awesome_motion_outlined,
                    '自动翻页',
                    _openAutoSettings,
                  ),
                  ('tts', Icons.record_voice_over_outlined, '朗读', _openTts),
                ])
              Expanded(
                child: _bottomAction(
                  key: ValueKey('mobile-action-$key'),
                  icon: icon,
                  label: label,
                  color: fg,
                  onTap: action,
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _bottomAction({
    required Key key,
    required IconData icon,
    required String label,
    required Color color,
    required VoidCallback onTap,
  }) => InkWell(
    key: key,
    onTap: onTap,
    borderRadius: BorderRadius.circular(8),
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 2, vertical: 6),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 20, color: color),
          const SizedBox(height: 3),
          Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              color: color,
              fontSize: 11,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
      ),
    ),
  );
}

class _MicroTickProgressPainter extends CustomPainter {
  const _MicroTickProgressPainter({
    required this.fraction,
    required this.tickColor,
    required this.accent,
  });

  final double fraction;
  final Color tickColor;
  final Color accent;

  @override
  void paint(Canvas canvas, Size size) {
    final count = math.max(20, (size.width / 8).floor());
    final tickPaint = Paint()..color = tickColor;
    for (var i = 0; i <= count; i++) {
      final x = size.width * i / count;
      final h = i % 5 == 0 ? 7.0 : 3.5;
      canvas.drawLine(
        Offset(x, size.height - h),
        Offset(x, size.height),
        tickPaint,
      );
    }
    final markerX = fraction.clamp(0.0, 1.0) * size.width;
    final activePaint = Paint()
      ..color = accent
      ..strokeWidth = 2;
    canvas.drawLine(
      Offset(0, size.height - 1),
      Offset(markerX, size.height - 1),
      activePaint,
    );
    canvas.drawLine(
      Offset(markerX, 1),
      Offset(markerX, size.height),
      activePaint,
    );
  }

  @override
  bool shouldRepaint(covariant _MicroTickProgressPainter old) =>
      old.fraction != fraction ||
      old.tickColor != tickColor ||
      old.accent != accent;
}
