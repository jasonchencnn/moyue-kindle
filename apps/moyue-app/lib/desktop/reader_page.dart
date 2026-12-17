import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../core/reader_tools.dart';
import '../state/app_state.dart';
import '../state/reader_prefs.dart';
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/native_reader_frame.dart';
import '../widgets/page_turn_transition.dart';
import '../widgets/reader_font_selector.dart';
import '../widgets/reader_tools.dart';
import '../widgets/reader_tts.dart';
import '../widgets/reader_word_canvas.dart';
import 'reader_assist.dart';
import 'reader_parallel.dart';
import 'reader_sidebar.dart';
import 'stealth_reader_controls.dart';

/// Desktop reader with independently collapsible navigation and tools.
class ReaderPage extends StatelessWidget {
  const ReaderPage({
    super.key,
    required this.state,
    required this.searchFocus,
    required this.openPalette,
  });

  final AppState state;
  final FocusNode searchFocus;
  final VoidCallback openPalette;

  @override
  Widget build(BuildContext context) {
    final book = state.activeBook;
    final position = state.position;
    if (book == null || position == null) return const SizedBox.shrink();
    final parallel = state.secondaryReader;
    final spread =
        parallel == null &&
        state.desktopReaderMode == DesktopReaderMode.dualPageSpread;
    final chapter = state.toc
        .where((entry) => entry.page <= position.page)
        .lastOrNull;
    final content = _body(context, book, spread, chapter);
    final tts = state.tts;
    if (state.stealthEnabled) {
      return StealthReaderControls(state: state, child: content);
    }
    final caliper = state.progressBarStyle == ProgressBarStyle.vernierCaliper;
    final t = context.moyue;
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
          child: Row(
            children: [
              IconButton(
                tooltip: '返回书库',
                onPressed: state.closeBook,
                icon: const Icon(Icons.arrow_back),
              ),
              Expanded(
                child: Text(
                  book.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontWeight: FontWeight.w700),
                ),
              ),
              IconButton(
                key: const Key('reader-nav-toggle'),
                isSelected: state.readerNavigationOpen,
                tooltip: '切换主导航',
                onPressed: state.toggleReaderNavigation,
                icon: const Icon(Icons.space_dashboard_outlined),
              ),
              IconButton(
                key: const Key('reader-sidebar-toggle'),
                isSelected: state.readerSidebarOpen,
                tooltip: '切换侧边目录（S / [）',
                onPressed: state.toggleReaderSidebar,
                icon: const Icon(Icons.vertical_split_outlined),
              ),
              IconButton(
                key: const Key('parallel-read-toggle'),
                tooltip: parallel == null ? '双书对照（Parallel Read）' : '关闭双书对照',
                isSelected: parallel != null,
                onPressed: () => toggleParallelReader(context, state),
                icon: const Icon(Icons.chrome_reader_mode_outlined),
              ),
              if (parallel != null)
                IconButton(
                  key: const Key('parallel-link-toggle'),
                  tooltip: '联动翻页',
                  isSelected: state.parallelLinked,
                  onPressed: state.toggleParallelLink,
                  icon: Icon(
                    state.parallelLinked ? Icons.link : Icons.link_off,
                  ),
                ),
              if (parallel == null)
                SegmentedButton<DesktopReaderMode>(
                  key: const Key('reader-layout-view'),
                  showSelectedIcon: false,
                  segments: const [
                    ButtonSegment(
                      value: DesktopReaderMode.asymmetricMarginalia,
                      label: Text('边注正文'),
                    ),
                    ButtonSegment(
                      value: DesktopReaderMode.dualPageSpread,
                      label: Text('无框双页'),
                    ),
                  ],
                  selected: {state.desktopReaderMode},
                  onSelectionChanged: (modes) =>
                      state.setDesktopReaderMode(modes.single),
                ),
              if (!state.isDemo) ReaderCloudMenu(state: state),
              IconButton(
                key: const Key('desktop-typography-button'),
                tooltip: '排版设置',
                onPressed: () => _showTypographyDialog(context, state),
                icon: const Icon(Icons.text_fields),
              ),
              PopupMenuButton<PageTurnAnimation>(
                key: const Key('desktop-page-turn-menu'),
                tooltip: '翻页动画（${state.pageTurnAnimation.label}）',
                icon: const Icon(Icons.auto_stories_outlined),
                initialValue: state.pageTurnAnimation,
                onSelected: state.setPageTurnAnimation,
                itemBuilder: (context) => [
                  for (final mode in PageTurnAnimation.values)
                    CheckedPopupMenuItem<PageTurnAnimation>(
                      value: mode,
                      checked: state.pageTurnAnimation == mode,
                      child: Text(mode.label),
                    ),
                ],
              ),
              IconButton(
                tooltip: caliper ? '切换到页码胶囊' : '切换到游标卡尺',
                onPressed: () => state.setProgressBarStyle(
                  caliper
                      ? ProgressBarStyle.minimalPill
                      : ProgressBarStyle.vernierCaliper,
                ),
                icon: Icon(caliper ? Icons.straighten : Icons.more_horiz),
              ),
              ReaderBookmarkButton(state: state),
              if (state.frame case final ReaderFrame frame)
                _PageHighlightButton(state: state, frame: frame),
              IconButton(
                key: const Key('assist-toggle'),
                isSelected: state.assistOpen,
                tooltip: '阅读辅助（N）',
                onPressed: () => state.setAssistOpen(!state.assistOpen),
                icon: const Icon(Icons.view_sidebar_outlined),
                selectedIcon: const Icon(Icons.view_sidebar),
              ),
              IconButton(
                key: const Key('desktop-tts-toggle'),
                tooltip: tts.active ? '停止朗读（T）' : '朗读本页（T）',
                isSelected: tts.active,
                onPressed: state.toggleReadAloud,
                icon: const Icon(Icons.record_voice_over_outlined),
              ),
              IconButton(
                key: const Key('desktop-ruler-toggle'),
                isSelected: state.desktopRuler,
                tooltip: '阅读标尺（R）',
                onPressed: state.toggleDesktopRuler,
                icon: const Icon(Icons.horizontal_rule),
                onLongPress: state.desktopRuler
                    ? state.flipRulerTracking
                    : null,
              ),
              IconButton(
                key: const Key('stealth-toggle'),
                tooltip: '开启摸鱼模式（M）',
                onPressed: () => state.setStealthEnabled(true),
                icon: const Icon(Icons.visibility_off_outlined),
              ),
              IconButton(
                key: const Key('reader-command-palette'),
                tooltip: '快捷命令',
                onPressed: openPalette,
                icon: const Icon(Icons.keyboard_command_key),
              ),
            ],
          ),
        ),
        Expanded(child: content),
        if (caliper)
          _Caliper(state: state, position: position)
        else
          _Pill(state: state, position: position),
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 3, 12, 6),
          child: Text(
            '${chapter?.title ?? '当前章节'} ${(chapterProgress(position, state.toc) * 100).round()}%'
            '  ·  全书 ${(position.fraction.clamp(0, 1) * 100).round()}%  ·  ${state.readingTime}',
            key: const Key('reader-progress-detail'),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: t.mono.copyWith(color: t.muted, fontSize: 11),
          ),
        ),
      ],
    );
  }

  Widget _body(
    BuildContext context,
    LibraryBook book,
    bool spread,
    ReaderTocEntry? chapter,
  ) {
    final stealth = state.stealthEnabled;
    final t = context.moyue;
    return LayoutBuilder(
      builder: (context, bounds) {
        final showLeft = state.readerSidebarOpen && !stealth;
        final showRight = state.assistOpen && !stealth;
        final sidebarWidth = math.min(232.0, bounds.maxWidth * .26);
        final assistWidth = math.min(390.0, bounds.maxWidth * .40);
        final docked = showRight && state.assistPinned;
        final parallel = state.secondaryReader;
        final primary = _PageContent(
          key: const Key('reader-marginalia'),
          frame: state.frame,
          state: state,
          heading: chapter?.title,
        );
        return Stack(
          children: [
            Positioned.fill(
              left: showLeft ? sidebarWidth : 0,
              right: docked ? assistWidth : 0,
              child: ColoredBox(
                key: const Key('desktop-reader-paper'),
                color: stealth ? Colors.transparent : state.paper.surface,
                child: LayoutBuilder(
                  builder: (context, bounds) => MouseRegion(
                    onHover:
                        !state.desktopRuler ||
                            !state.rulerFollowsPointer ||
                            bounds.maxHeight == 0
                        ? null
                        : (event) => state.moveDesktopRuler(
                            event.localPosition.dy / bounds.maxHeight,
                          ),
                    child: Stack(
                      fit: StackFit.expand,
                      children: [
                        if (parallel != null)
                          ReaderParallel(
                            state: state,
                            reader: parallel,
                            primary: primary,
                            secondary: _PageContent(
                              key: ValueKey(parallel.book.hash),
                              frame: parallel.frame,
                              state: state,
                              secondary: true,
                            ),
                          )
                        else
                          PageTurnTransition(
                            key: const Key('desktop-page-turn-transition'),
                            pageKey:
                                '${book.hash}:${state.position?.page ?? 0}',
                            pageIndex: state.position?.page ?? 0,
                            mode: state.pageTurnAnimation,
                            paperColor: stealth
                                ? Colors.transparent
                                : state.paper.surface,
                            child: spread ? _Spread(state: state) : primary,
                          ),
                        if (state.desktopRuler)
                          ReadingRuler(
                            fraction: state.desktopRulerPosition,
                            tint: t.accent,
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            if (showLeft)
              Positioned(
                left: 0,
                top: 0,
                bottom: 0,
                width: sidebarWidth,
                child: ReaderSidebar(
                  key: ValueKey('reader-sidebar-${book.hash}'),
                  state: state,
                  searchFocus: searchFocus,
                ),
              ),
            if (state.tts.active || state.tts.error != null)
              Positioned(
                left: (showLeft ? sidebarWidth : 0) + 8,
                right: (showRight ? assistWidth : 0) + 8,
                bottom: stealth ? 54 : 8,
                child: Center(
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 440),
                    child: Material(
                      key: const Key('desktop-tts-float'),
                      color: Theme.of(context).colorScheme.surface.withValues(
                        alpha: stealth ? .78 : .98,
                      ),
                      borderRadius: BorderRadius.circular(12),
                      elevation: stealth ? 0 : 3,
                      child: Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        child: ReaderTtsControls(
                          controller: state.tts,
                          onClose: state.tts.dismiss,
                          compact: true,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            if (showRight)
              Positioned(
                top: docked ? 0 : 10,
                bottom: docked ? 0 : 10,
                right: docked ? 0 : 10,
                width: assistWidth,
                child: ReaderAssist(key: ValueKey(book.hash), state: state),
              ),
          ],
        );
      },
    );
  }
}

class _PageHighlightButton extends StatelessWidget {
  const _PageHighlightButton({required this.state, required this.frame});

  final AppState state;
  final ReaderFrame frame;

  @override
  Widget build(BuildContext context) => PopupMenuButton<ReaderHighlight>(
    key: const Key('desktop-highlight-menu'),
    tooltip: '整页高亮',
    icon: const Icon(Icons.border_color_outlined),
    onSelected: (color) => state.setHighlight(frame, null, color),
    itemBuilder: (context) => [
      for (final color in ReaderHighlight.values)
        PopupMenuItem(
          value: color,
          child: ListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            leading: Icon(Icons.circle, color: color.color, size: 18),
            title: Text(color.label),
          ),
        ),
      if (state
          .highlightsAt(frame.position.xpointer)
          .any((mark) => mark.text == null))
        PopupMenuItem(
          onTap: () => state.setHighlight(frame, null, null),
          child: const Text('移除整页高亮'),
        ),
    ],
  );
}

class _Spread extends StatelessWidget {
  const _Spread({required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) => Row(
    key: const Key('reader-spread'),
    children: [
      Expanded(
        child: _PageContent(frame: state.frame, state: state, spread: true),
      ),
      Container(
        width: 14,
        decoration: state.stealthEnabled
            ? null
            : BoxDecoration(
                gradient: LinearGradient(
                  colors: [
                    state.paper.surface,
                    state.paper.ink.withValues(alpha: .13),
                    state.paper.surface,
                  ],
                ),
              ),
      ),
      Expanded(
        child: _PageContent(frame: state.nextFrame, state: state),
      ),
    ],
  );
}

class _PageContent extends StatelessWidget {
  const _PageContent({
    super.key,
    required this.frame,
    required this.state,
    this.heading,
    this.spread = false,
    this.secondary = false,
  });

  final ReaderFrame? frame;
  final AppState state;
  final String? heading;
  final bool spread;
  final bool secondary;

  // The native reader uses a fixed Xuan paper with red=250 and ink red=26.
  // Map coverage to alpha so the wallpaper shows through the rendered raster.
  ColorFilter _transparentInk(Color ink) {
    const slope = -255 / (250 - 26);
    return ColorFilter.matrix([
      0,
      0,
      0,
      0,
      ink.r * 255,
      0,
      0,
      0,
      0,
      ink.g * 255,
      0,
      0,
      0,
      0,
      ink.b * 255,
      slope * ink.a,
      0,
      0,
      250 / (250 - 26) * ink.a,
      0,
    ]);
  }

  List<TextSpan> _highlightSpans(String text, Iterable<ReaderNote> notes) {
    final spans = <TextSpan>[];
    final matches = <({int start, int end, Color color})>[];
    for (final note in notes) {
      final selection = note.text;
      final color = ReaderHighlight.parse(note.color);
      if (selection == null || selection.isEmpty || color == null) continue;
      final start = text.indexOf(selection);
      if (start >= 0) {
        matches.add((
          start: start,
          end: start + selection.length,
          color: color,
        ));
      }
    }
    matches.sort((a, b) => a.start.compareTo(b.start));
    var offset = 0;
    for (final match in matches) {
      if (match.end <= offset) continue;
      final start = math.max(offset, match.start);
      if (start > offset) {
        spans.add(TextSpan(text: text.substring(offset, start)));
      }
      spans.add(
        TextSpan(
          text: text.substring(start, match.end),
          style: TextStyle(backgroundColor: match.color.withValues(alpha: .40)),
        ),
      );
      offset = match.end;
    }
    if (offset < text.length) spans.add(TextSpan(text: text.substring(offset)));
    return spans;
  }

  @override
  Widget build(BuildContext context) {
    final frame = this.frame;
    if (frame == null) return const SizedBox.expand();
    final stealth = state.stealthEnabled;
    final ink = stealth
        ? state.stealthInk.resolve(state.paper)
        : state.paper.ink;
    final marks = secondary
        ? (state.secondaryReader?.notes ?? const <ReaderNote>[]).where(
            (note) =>
                note.style == 'highlight' &&
                note.xpointer0 == frame.position.xpointer,
          )
        : state.highlightsAt(frame.position.xpointer);
    final pageColor = ReaderHighlight.parse(
      marks.where((note) => note.text == null).lastOrNull?.color,
    );
    void openCompanion(String text, String anchor) =>
        state.openCompanionSelection(frame, text, anchor);
    final companion = secondary || stealth ? null : openCompanion;
    final Widget page;
    if (frame.pixels != null) {
      final native = ReaderBitmapPage(
        state: state,
        frame: frame,
        secondary: secondary,
        onCompanion: companion,
        filter: stealth ? _transparentInk(ink) : state.paper.nativeColorFilter,
      );
      page = frame == state.frame || secondary
          ? ReaderViewport(
              state: state,
              spread: spread,
              secondary: secondary,
              child: native,
            )
          : native;
    } else {
      final text = frame.text ?? '';
      final textStyle = readingTypeface.copyWith(
        fontFamily: state.fontFace,
        color: ink,
        fontSize: state.fontSize,
        height: state.lineHeight,
      );
      page = SingleChildScrollView(
        key: ValueKey(frame.position.page),
        padding: EdgeInsets.symmetric(
          horizontal: state.secondaryReader != null
              ? 12
              : state.assistOpen && state.assistPinned && !stealth
              ? math.min(state.margin, 24)
              : math.min(state.margin, 48),
          vertical: stealth ? 20 : 30,
        ),
        child: Center(
          child: ConstrainedBox(
            constraints: BoxConstraints(
              maxWidth: state.readerSidebarOpen && !stealth ? 610 : 960,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (!stealth && heading != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 20),
                    child: Text(
                      heading!,
                      style: readingTypeface.copyWith(
                        fontSize: state.fontSize + 12,
                        color: ink,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ReaderWordCanvas(
                  state: state,
                  frame: frame,
                  text: text,
                  textStyle: textStyle,
                  secondary: secondary,
                  onCompanion: companion,
                  child: SelectableText.rich(
                    TextSpan(children: _highlightSpans(text, marks)),
                    style: textStyle,
                    contextMenuBuilder: (menuContext, editable) {
                      final selection = editable.textEditingValue.selection;
                      return AdaptiveTextSelectionToolbar.buttonItems(
                        anchors: editable.contextMenuAnchors,
                        buttonItems: [
                          ...editable.contextMenuButtonItems,
                          if (companion != null &&
                              selection.isValid &&
                              !selection.isCollapsed)
                            ContextMenuButtonItem(
                              label: 'AI 伴读',
                              onPressed: () {
                                final excerpt = selection.textInside(text);
                                final anchor =
                                    frame.words
                                        .where(
                                          (word) =>
                                              (word.textEnd ?? 0) >
                                              selection.start,
                                        )
                                        .firstOrNull
                                        ?.start ??
                                    frame.position.xpointer;
                                ContextMenuController.removeAny();
                                companion(excerpt, anchor);
                              },
                            ),
                          if (!secondary &&
                              selection.isValid &&
                              !selection.isCollapsed)
                            ContextMenuButtonItem(
                              label: '高亮颜色',
                              onPressed: () {
                                final selected = selection.textInside(text);
                                ContextMenuController.removeAny();
                                showDialog<void>(
                                  context: context,
                                  builder: (dialogContext) => AlertDialog(
                                    title: const Text('高亮颜色'),
                                    content: HighlightPalette(
                                      onSelected: (color) {
                                        Navigator.pop(dialogContext);
                                        state.setHighlight(
                                          frame,
                                          selected,
                                          color,
                                        );
                                      },
                                    ),
                                    actions: [
                                      TextButton(
                                        onPressed: () {
                                          Navigator.pop(dialogContext);
                                          state.setHighlight(
                                            frame,
                                            selected,
                                            null,
                                          );
                                        },
                                        child: const Text('移除高亮'),
                                      ),
                                    ],
                                  ),
                                );
                              },
                            ),
                        ],
                      );
                    },
                  ),
                ),
                if (!stealth) ...[
                  const SizedBox(height: 20),
                  Text(
                    (frame.position.page + 1).toString().padLeft(2, '0'),
                    style: context.moyue.mono.copyWith(color: ink),
                  ),
                ],
              ],
            ),
          ),
        ),
      );
    }
    if (stealth && state.stealthBackdrop) {
      return ColoredBox(
        key: const Key('stealth-reading-backdrop'),
        color: ink.computeLuminance() > .5
            ? const Color(0xbf101116)
            : const Color(0xccefece5),
        child: page,
      );
    }
    if (pageColor == null || stealth) return page;
    return DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        border: Border(left: BorderSide(color: pageColor, width: 4)),
      ),
      child: page,
    );
  }
}

class _Caliper extends StatefulWidget {
  const _Caliper({required this.state, required this.position});

  final AppState state;
  final ReaderPosition position;

  @override
  State<_Caliper> createState() => _CaliperState();
}

class _CaliperState extends State<_Caliper> {
  double? _dragValue;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final count = widget.position.pageCount;
    final page = _dragValue ?? widget.position.page.toDouble();
    final max = math.max(1, count - 1).toDouble();
    return Container(
      key: const Key('progress-caliper'),
      decoration: BoxDecoration(
        color: t.console,
        border: Border(top: BorderSide(color: t.rule)),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 4),
      child: Row(
        children: [
          _Arrow(state: widget.state, delta: -1, color: t.onConsole),
          Expanded(
            child: SizedBox(
              height: 45,
              child: Stack(
                alignment: Alignment.center,
                children: [
                  Positioned.fill(
                    left: 18,
                    right: 18,
                    child: CustomPaint(
                      painter: _Ticks(
                        t.onConsole.withValues(alpha: .48),
                        t.accent,
                        page / max,
                      ),
                    ),
                  ),
                  SliderTheme(
                    data: SliderTheme.of(context).copyWith(
                      trackHeight: 0,
                      thumbShape: const RoundSliderThumbShape(
                        enabledThumbRadius: 5,
                      ),
                      activeTrackColor: Colors.transparent,
                      inactiveTrackColor: Colors.transparent,
                    ),
                    child: Semantics(
                      label: '阅读进度',
                      child: Slider(
                        max: max,
                        value: page.clamp(0, max),
                        onChanged: count <= 1
                            ? null
                            : (value) => setState(() => _dragValue = value),
                        onChangeEnd: (value) {
                          setState(() => _dragValue = null);
                          widget.state.goToPage(value.round());
                        },
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
          SizedBox(
            width: 110,
            child: Text(
              '${page.round() + 1} / $count',
              textAlign: TextAlign.center,
              style: t.mono.copyWith(color: t.onConsole, fontSize: 13),
            ),
          ),
          _Arrow(state: widget.state, delta: 1, color: t.onConsole),
        ],
      ),
    );
  }
}

class _Ticks extends CustomPainter {
  const _Ticks(this.rule, this.accent, this.fraction);

  final Color rule;
  final Color accent;
  final double fraction;

  @override
  void paint(Canvas canvas, Size size) {
    final count = math.max(1, (size.width / 8).floor());
    final paint = Paint()..color = rule;
    for (var tick = 0; tick <= count; tick++) {
      final x = size.width * tick / count;
      final height = tick % 5 == 0 ? 12.0 : 6.0;
      canvas.drawLine(Offset(x, 34 - height), Offset(x, 34), paint);
    }
    paint
      ..color = accent
      ..strokeWidth = 2;
    final marker = fraction.clamp(0, 1) * size.width;
    canvas.drawLine(Offset(marker, 8), Offset(marker, 37), paint);
  }

  @override
  bool shouldRepaint(covariant _Ticks old) =>
      old.fraction != fraction || old.rule != rule || old.accent != accent;
}

class _Pill extends StatelessWidget {
  const _Pill({required this.state, required this.position});

  final AppState state;
  final ReaderPosition position;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 5),
      child: DecoratedBox(
        key: const Key('progress-pill'),
        decoration: BoxDecoration(
          color: t.panel,
          border: Border.all(color: t.rule),
          borderRadius: BorderRadius.circular(28),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            _Arrow(state: state, delta: -1, color: t.ink),
            Text('${position.page + 1} / ${position.pageCount}', style: t.mono),
            _Arrow(state: state, delta: 1, color: t.ink),
          ],
        ),
      ),
    );
  }
}

class _Arrow extends StatelessWidget {
  const _Arrow({required this.state, required this.delta, required this.color});

  final AppState state;
  final int delta;
  final Color color;

  @override
  Widget build(BuildContext context) {
    final position = state.position!;
    final spread =
        state.desktopReaderMode == DesktopReaderMode.dualPageSpread &&
        state.nextFrame != null;
    final blocked = delta < 0
        ? position.page == 0
        : position.page + (spread ? 2 : 1) >= position.pageCount;
    return IconButton(
      color: color,
      tooltip: delta > 0 ? '下一页' : '上一页',
      onPressed: blocked ? null : () => state.turnPage(delta),
      icon: Icon(delta > 0 ? Icons.chevron_right : Icons.chevron_left),
    );
  }
}

Future<void> _showTypographyDialog(BuildContext context, AppState state) =>
    showDialog<void>(
      context: context,
      builder: (dialogContext) => ListenableBuilder(
        listenable: state,
        builder: (context, _) => _DesktopTypographyDialog(
          state: state,
          onClose: () => Navigator.of(dialogContext).pop(),
        ),
      ),
    );

class _DesktopTypographyDialog extends StatefulWidget {
  const _DesktopTypographyDialog({required this.state, required this.onClose});

  final AppState state;
  final VoidCallback onClose;

  @override
  State<_DesktopTypographyDialog> createState() =>
      _DesktopTypographyDialogState();
}

class _DesktopTypographyDialogState extends State<_DesktopTypographyDialog> {
  static const _tabs = ['字体', '间距', '版式', '辅助'];
  int _tab = 0;

  AppState get state => widget.state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final maxBodyHeight = math.max(
      200.0,
      MediaQuery.sizeOf(context).height * 0.65,
    );
    return AlertDialog(
      key: const Key('desktop-typography-dialog'),
      titlePadding: const EdgeInsets.fromLTRB(20, 14, 12, 0),
      contentPadding: const EdgeInsets.fromLTRB(20, 8, 20, 16),
      title: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(
            children: [
              const Expanded(child: Text('排版设置')),
              IconButton(
                key: const Key('desktop-typography-close'),
                tooltip: '关闭',
                onPressed: widget.onClose,
                icon: const Icon(Icons.close),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              for (var i = 0; i < _tabs.length; i++)
                Expanded(
                  child: InkWell(
                    key: ValueKey('desktop-typeset-tab-$i'),
                    onTap: () => setState(() => _tab = i),
                    child: Container(
                      padding: const EdgeInsets.symmetric(vertical: 8),
                      decoration: BoxDecoration(
                        border: Border(
                          bottom: BorderSide(
                            color: _tab == i ? t.accent : Colors.transparent,
                            width: 2.5,
                          ),
                        ),
                      ),
                      child: Text(
                        _tabs[i],
                        textAlign: TextAlign.center,
                        style: TextStyle(
                          fontSize: 13,
                          color: _tab == i ? t.ink : t.muted,
                          fontWeight: _tab == i
                              ? FontWeight.w700
                              : FontWeight.w500,
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
          Divider(color: t.rule, height: 1),
        ],
      ),
      content: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: 480, maxHeight: maxBodyHeight),
        child: SizedBox(
          width: 480,
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                switch (_tab) {
                  0 => _buildFontTab(t),
                  1 => _buildSpacingTab(),
                  2 => _buildLayoutTab(t),
                  _ => _buildAssistTab(t),
                },
                const SizedBox(height: 12),
                Divider(color: t.rule, height: 16),
                Text(
                  '纸张配色',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: t.muted,
                  ),
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    for (final paper in ReaderPaper.values)
                      ChoiceChip(
                        key: ValueKey('desktop-paper-${paper.name}'),
                        label: Text(paper.label),
                        selected: state.paper == paper,
                        onSelected: (_) => state.setPaper(paper),
                      ),
                  ],
                ),
                const SizedBox(height: 12),
                Text(
                  '视觉主题',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: t.muted,
                  ),
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    ChoiceChip(
                      key: const Key('desktop-theme-v3'),
                      label: const Text('v3 前卫曜石'),
                      selected: state.themeStyle == MoyueThemeStyle.avantGarde,
                      onSelected: (_) =>
                          state.setThemeStyle(MoyueThemeStyle.avantGarde),
                    ),
                    ChoiceChip(
                      key: const Key('desktop-theme-v2'),
                      label: const Text('v2 流光时尚'),
                      selected: state.themeStyle == MoyueThemeStyle.editorial,
                      onSelected: (_) =>
                          state.setThemeStyle(MoyueThemeStyle.editorial),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildFontTab(MoyueThemeTokens t) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      ReaderFontSelector(state: state, foreground: t.ink, surface: t.panel),
      const SizedBox(height: 12),
      _TypographySlider(
        sliderKey: const Key('desktop-font-slider'),
        label: '字号',
        valueText: '${state.fontSize.toStringAsFixed(0)} px',
        value: state.fontSize.clamp(
          ReaderPrefs.minFontSize,
          ReaderPrefs.maxFontSize,
        ),
        min: ReaderPrefs.minFontSize,
        max: ReaderPrefs.maxFontSize,
        divisions: (ReaderPrefs.maxFontSize - ReaderPrefs.minFontSize).round(),
        onChanged: state.setFontSize,
      ),
      const SizedBox(height: 8),
      Row(
        children: [
          Text(
            '字重',
            style: TextStyle(
              fontSize: 12,
              fontWeight: FontWeight.w700,
              color: t.muted,
            ),
          ),
          const SizedBox(width: 8),
          Text(
            '${state.fontWeight}',
            key: const Key('desktop-weight-readout'),
            style: t.mono,
          ),
          const Spacer(),
          OutlinedButton(
            key: const Key('desktop-weight-decrease'),
            onPressed: state.fontWeight <= ReaderPrefs.minFontWeight
                ? null
                : () => state.setFontWeight(state.fontWeight - 25),
            child: const Text('-25'),
          ),
          const SizedBox(width: 6),
          OutlinedButton(
            key: const Key('desktop-weight-increase'),
            onPressed: state.fontWeight >= ReaderPrefs.maxFontWeight
                ? null
                : () => state.setFontWeight(state.fontWeight + 25),
            child: const Text('+25'),
          ),
        ],
      ),
      const SizedBox(height: 8),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final preset in const [
            (weight: 300, label: '细 300'),
            (weight: 400, label: '常规 400'),
            (weight: 600, label: '粗 600'),
          ])
            ChoiceChip(
              key: ValueKey('desktop-weight-${preset.weight}'),
              label: Text(preset.label),
              selected: state.fontWeight == preset.weight,
              onSelected: (_) => state.setFontWeight(preset.weight),
            ),
        ],
      ),
      const SizedBox(height: 8),
      SwitchListTile(
        key: const Key('desktop-embedded-fonts'),
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: const Text('书内字体', style: TextStyle(fontSize: 13)),
        subtitle: Text(
          state.fineTypesetting && state.embeddedFonts
              ? '已使用书内字体，关闭可自定义'
              : '优先使用电子书内嵌字体',
          style: const TextStyle(fontSize: 11),
        ),
        value: state.embeddedFonts,
        onChanged: state.setEmbeddedFonts,
      ),
      SwitchListTile(
        key: const Key('desktop-force-bw'),
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: const Text('黑白强化', style: TextStyle(fontSize: 13)),
        subtitle: const Text(
          '纯黑文字描边抗锯齿，提升正文对比度',
          style: TextStyle(fontSize: 11),
        ),
        value: state.forceBwText,
        onChanged: state.setForceBwText,
      ),
    ],
  );

  Widget _buildSpacingTab() => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _TypographySlider(
        sliderKey: const Key('desktop-line-height-slider'),
        label: '行距',
        valueText: state.lineHeight.toStringAsFixed(2),
        value: state.lineHeight.clamp(
          ReaderPrefs.minLineHeight,
          ReaderPrefs.maxLineHeight,
        ),
        min: ReaderPrefs.minLineHeight,
        max: ReaderPrefs.maxLineHeight,
        divisions: 32,
        onChanged: state.setLineHeight,
      ),
      _TypographySlider(
        sliderKey: const Key('desktop-margin-slider'),
        label: '左右页边距',
        valueText: '${state.margin.toStringAsFixed(0)} px',
        value: state.margin.clamp(ReaderPrefs.minMargin, ReaderPrefs.maxMargin),
        min: ReaderPrefs.minMargin,
        max: ReaderPrefs.maxMargin,
        divisions: 44,
        onChanged: state.setMargin,
      ),
      _TypographySlider(
        sliderKey: const Key('desktop-margin-vertical-slider'),
        label: '上下页边距',
        valueText: '${state.marginVertical.toStringAsFixed(0)} px',
        value: state.marginVertical.clamp(
          ReaderPrefs.minMarginVertical,
          ReaderPrefs.maxMarginVertical,
        ),
        min: ReaderPrefs.minMarginVertical,
        max: ReaderPrefs.maxMarginVertical,
        divisions: 44,
        onChanged: state.setMarginVertical,
      ),
      _TypographySlider(
        sliderKey: const Key('desktop-indent-slider'),
        label: '首行缩进',
        valueText: '${state.firstLineIndentEm.toStringAsFixed(1)} em',
        value: state.firstLineIndentEm.clamp(
          ReaderPrefs.minFirstLineIndentEm,
          ReaderPrefs.maxFirstLineIndentEm,
        ),
        min: ReaderPrefs.minFirstLineIndentEm,
        max: ReaderPrefs.maxFirstLineIndentEm,
        divisions: 8,
        onChanged: state.setFirstLineIndentEm,
      ),
      _TypographySlider(
        sliderKey: const Key('desktop-paragraph-spacing-slider'),
        label: '段间距',
        valueText: '${state.paragraphSpacingEm.toStringAsFixed(1)} em',
        value: state.paragraphSpacingEm.clamp(
          ReaderPrefs.minParagraphSpacingEm,
          ReaderPrefs.maxParagraphSpacingEm,
        ),
        min: ReaderPrefs.minParagraphSpacingEm,
        max: ReaderPrefs.maxParagraphSpacingEm,
        divisions: 20,
        onChanged: state.setParagraphSpacingEm,
      ),
      _TypographySlider(
        sliderKey: const Key('desktop-letter-spacing-slider'),
        label: '字距',
        valueText: _formatDesktopLetterSpacing(state.letterSpacingEm),
        value: state.letterSpacingEm.clamp(
          ReaderPrefs.minLetterSpacingEm,
          ReaderPrefs.maxLetterSpacingEm,
        ),
        min: ReaderPrefs.minLetterSpacingEm,
        max: ReaderPrefs.maxLetterSpacingEm,
        divisions: 12,
        onChanged: state.setLetterSpacingEm,
      ),
    ],
  );

  Widget _buildLayoutTab(MoyueThemeTokens t) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      SwitchListTile(
        key: const Key('desktop-fine-typesetting'),
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: const Text('多看精排', style: TextStyle(fontSize: 13)),
        value: state.fineTypesetting,
        onChanged: state.setFineTypesetting,
      ),
      SwitchListTile(
        key: const Key('desktop-embedded-styles'),
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: const Text('书内样式', style: TextStyle(fontSize: 13)),
        value: state.embeddedStyles,
        onChanged: state.setEmbeddedStyles,
      ),
      SwitchListTile(
        key: const Key('desktop-punctuation-trim'),
        contentPadding: EdgeInsets.zero,
        dense: true,
        title: const Text('标点挤压', style: TextStyle(fontSize: 13)),
        value: state.punctuationTrim,
        onChanged: state.setPunctuationTrim,
      ),
      const SizedBox(height: 8),
      Text(
        '排版方向',
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w700,
          color: t.muted,
        ),
      ),
      const SizedBox(height: 6),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          ChoiceChip(
            key: const Key('desktop-writing-horizontal'),
            label: const Text('横排'),
            selected: !state.vertical,
            onSelected: (_) => state.setVertical(false),
          ),
          ChoiceChip(
            key: const Key('desktop-writing-vertical'),
            label: const Text('竖排'),
            selected: state.vertical,
            onSelected: (_) => state.setVertical(true),
          ),
        ],
      ),
      const SizedBox(height: 12),
      Text(
        '简繁转换',
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w700,
          color: t.muted,
        ),
      ),
      const SizedBox(height: 6),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final mode in ReaderScriptConversion.values)
            ChoiceChip(
              key: ValueKey('desktop-script-${mode.name}'),
              label: Text(mode.label),
              selected: state.scriptConversion == mode,
              onSelected: (_) => state.setScriptConversion(mode),
            ),
        ],
      ),
      const SizedBox(height: 12),
      Text(
        '翻页动画',
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w700,
          color: t.muted,
        ),
      ),
      const SizedBox(height: 6),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final mode in PageTurnAnimation.values)
            ChoiceChip(
              key: ValueKey('desktop-page-turn-${mode.name}'),
              label: Text(mode.label),
              selected: state.pageTurnAnimation == mode,
              onSelected: (_) => state.setPageTurnAnimation(mode),
            ),
        ],
      ),
    ],
  );

  Widget _buildAssistTab(MoyueThemeTokens t) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(
        '文字下划线',
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w700,
          color: t.muted,
        ),
      ),
      const SizedBox(height: 6),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final style in ReaderUnderlineStyle.values)
            ChoiceChip(
              key: ValueKey('desktop-underline-${style.name}'),
              label: Text(style.label),
              selected: state.underlineStyle == style,
              onSelected: (_) => state.setUnderlineStyle(style),
            ),
        ],
      ),
      const SizedBox(height: 12),
      Text(
        '划线范围',
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w700,
          color: t.muted,
        ),
      ),
      const SizedBox(height: 6),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final scope in ReaderUnderlineScope.values)
            ChoiceChip(
              key: ValueKey('desktop-underline-scope-${scope.name}'),
              label: Text(scope.label),
              selected: state.underlineScope == scope,
              onSelected: (_) => state.setUnderlineScope(scope),
            ),
        ],
      ),
    ],
  );
}

String _formatDesktopLetterSpacing(double value) {
  final rounded = (value * 100).round() / 100;
  final prefix = rounded > 0.001 ? '+' : '';
  return '$prefix${rounded.toStringAsFixed(2)} em';
}

class _TypographySlider extends StatelessWidget {
  const _TypographySlider({
    this.sliderKey,
    required this.label,
    required this.valueText,
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  final Key? sliderKey;
  final String label;
  final String valueText;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            Text(
              label,
              style: TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: t.muted,
              ),
            ),
            Text(valueText, style: t.mono),
          ],
        ),
        Slider(
          key: sliderKey,
          value: value,
          min: min,
          max: max,
          divisions: divisions,
          onChanged: onChanged,
        ),
      ],
    );
  }
}
