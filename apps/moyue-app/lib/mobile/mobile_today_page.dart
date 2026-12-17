import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../core/demo_books.dart';
import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/original_book_cover.dart';
import 'mobile_widgets.dart';

/// M01. Today & continue reading poster view, adapting between v3 avant-garde
/// exhibition poster and v2 ambient editorial hero card.
class MobileTodayPage extends StatelessWidget {
  const MobileTodayPage({
    super.key,
    required this.state,
    required this.onOpenSync,
  });

  final AppState state;
  final VoidCallback onOpenSync;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final book = state.focusedBook;
    final recentBooks = state.books.take(5).toList();
    final stats = _MobileReadingStats.fromState(state);
    return SingleChildScrollView(
      key: const Key('mobile-today-scroll'),
      padding: const EdgeInsets.fromLTRB(20, MoyueSpace.md, 20, 112),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _header(context, t),
          const SizedBox(height: MoyueSpace.md),
          if (book != null)
            t.editorial
                ? _editorialHeroCard(context, t, book)
                : _avantGardePoster(context, t, book)
          else
            MobileSurfaceCard(
              child: Text(
                '暂无藏书，前往书库开始阅读',
                style: TextStyle(color: t.muted, fontSize: 15),
              ),
            ),
          const SizedBox(height: 18),
          t.editorial
              ? _editorialReadingRing(t, stats)
              : _avantGardeStatsStrip(t, stats),
          const SizedBox(height: 18),
          _dailyExcerpt(t),
          if (recentBooks.isNotEmpty) ...[
            const SizedBox(height: 22),
            Row(
              children: [
                Text(
                  '最近阅读',
                  style: TextStyle(
                    color: t.ink,
                    fontSize: 16,
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(width: 8),
                Text(
                  '${recentBooks.length} 本',
                  style: t.mono.copyWith(color: t.muted),
                ),
              ],
            ),
            const SizedBox(height: 12),
            SizedBox(
              height: 176,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: recentBooks.length,
                separatorBuilder: (_, _) => const SizedBox(width: 12),
                itemBuilder: (context, index) {
                  final item = recentBooks[index];
                  return _RecentBookTile(
                    state: state,
                    book: item,
                    onTap: () => state.openBook(item),
                  );
                },
              ),
            ),
          ],
        ],
      ),
    );
  }

  Widget _header(BuildContext context, MoyueThemeTokens t) => Row(
    children: [
      Text(
        '墨阅',
        style: TextStyle(
          color: t.ink,
          fontSize: 22,
          fontWeight: FontWeight.w900,
          letterSpacing: -0.5,
        ),
      ),
      const SizedBox(width: MoyueSpace.sm),
      Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
        decoration: BoxDecoration(
          color: t.editorial ? t.panel : t.console,
          borderRadius: BorderRadius.circular(t.pillRadius),
          border: Border.all(color: t.editorial ? t.rule : t.console),
        ),
        child: Text(
          t.editorial ? 'v2 流光' : 'TODAY · v3',
          style: t.mono.copyWith(
            fontSize: 10,
            color: t.editorial ? t.accent : t.onConsole,
          ),
        ),
      ),
      const Spacer(),
      Flexible(
        child: InkWell(
          key: const Key('mobile-today-sync-chip'),
          onTap: onOpenSync,
          borderRadius: BorderRadius.circular(999),
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            decoration: BoxDecoration(
              color: t.panel,
              borderRadius: BorderRadius.circular(t.pillRadius),
              border: Border.all(color: t.rule),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.circle, size: 7, color: t.accent),
                const SizedBox(width: 6),
                Flexible(
                  child: Text(
                    state.syncStatus,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: t.mono.copyWith(color: t.ink, letterSpacing: 0),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    ],
  );

  /// v3 Avant-Garde full-width hardcover poster with vertical title column.
  Widget _avantGardePoster(
    BuildContext context,
    MoyueThemeTokens t,
    LibraryBook book,
  ) {
    final progress = bookProgress(book);
    final percent = (progress * 100).round();
    final pageLabel = book.currentPage != null && book.totalPages != null
        ? '${book.currentPage.toString().padLeft(2, '0')} / ${book.totalPages}'
        : 'NEW · ${book.totalPages ?? 18} P';
    return Container(
      key: const Key('mobile-m01-v3-poster'),
      decoration: BoxDecoration(
        color: t.console,
        border: Border.all(color: t.console),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            height: 296,
            child: Stack(
              fit: StackFit.expand,
              children: [
                OriginalBookCover(
                  state: state,
                  book: book,
                  fallback: book.hash == 'demo-0'
                      ? Image.asset(
                          'assets/covers/architecture.jpg',
                          fit: BoxFit.cover,
                          errorBuilder: (_, error, stack) =>
                              ColoredBox(color: mobileCoverColor(book)),
                        )
                      : ColoredBox(color: mobileCoverColor(book)),
                ),
                const DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      colors: [
                        Color(0x9909090b),
                        Color(0x2809090b),
                        Color(0xe609090b),
                      ],
                      stops: [0.0, 0.45, 1.0],
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                    ),
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.all(18),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Container(width: 8, height: 8, color: t.accent),
                                const SizedBox(width: 8),
                                Text(
                                  'CONTINUE READING',
                                  style: t.mono.copyWith(
                                    color: t.onConsole,
                                    fontSize: 10,
                                  ),
                                ),
                              ],
                            ),
                            const Spacer(),
                            Text(
                              '$percent%',
                              style: t.display.copyWith(
                                color: t.onConsole,
                                fontSize: 48,
                                letterSpacing: -1.0,
                              ),
                            ),
                            const SizedBox(height: 6),
                            Text(
                              '${book.author} · ${book.format}',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: t.mono.copyWith(
                                color: t.onConsole.withValues(alpha: .78),
                                letterSpacing: 0.4,
                              ),
                            ),
                            const SizedBox(height: 4),
                            Text(
                              'PAGE $pageLabel',
                              style: t.mono.copyWith(color: t.accent),
                            ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 12),
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 11,
                          vertical: 14,
                        ),
                        decoration: BoxDecoration(
                          color: const Color(0xc409090b),
                          border: Border.all(
                            color: t.onConsole.withValues(alpha: .28),
                          ),
                        ),
                        child: Center(
                          child: FittedBox(
                            fit: BoxFit.scaleDown,
                            child: VerticalBookTitle(
                              title: book.title,
                              maxChars: 8,
                              style: TextStyle(
                                color: t.onConsole,
                                fontSize: 22,
                                height: 1.22,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          LinearProgressIndicator(
            value: progress == 0 ? 0.05 : progress,
            minHeight: 3,
            color: t.accent,
            backgroundColor: const Color(0xff27272a),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(18, 14, 18, 16),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        book.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: readingTypeface.copyWith(
                          color: t.onConsole,
                          fontSize: 18,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        book.currentPage == null
                            ? '准备开启第一章'
                            : '上次读到第 ${book.currentPage} 页',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          color: t.onConsole.withValues(alpha: .72),
                          fontSize: 12,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 12),
                FilledButton.icon(
                  key: const Key('mobile-continue-reading'),
                  style: FilledButton.styleFrom(
                    backgroundColor: t.accent,
                    foregroundColor: t.console,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 11,
                    ),
                  ),
                  onPressed: () => state.openBook(book),
                  icon: const Icon(Icons.arrow_outward, size: 16),
                  label: Text(
                    book.currentPage == null ? '开始阅读' : '继续阅读',
                    style: const TextStyle(fontWeight: FontWeight.w700),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  /// v2 Editorial ambient hero card with cover tint and soft glass details.
  Widget _editorialHeroCard(
    BuildContext context,
    MoyueThemeTokens t,
    LibraryBook book,
  ) {
    final tint = mobileCoverColor(book);
    final progress = bookProgress(book);
    final percent = (progress * 100).round();
    return Container(
      key: const Key('mobile-m01-v2-hero'),
      padding: const EdgeInsets.all(MoyueSpace.md),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(20),
        gradient: LinearGradient(
          colors: [
            Color.lerp(tint, Colors.white, .84)!,
            Color.lerp(t.accent, Colors.white, .92)!,
          ],
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
        ),
        border: Border.all(color: t.rule),
        boxShadow: const [
          BoxShadow(
            color: Color(0x0d0f172a),
            offset: Offset(0, 6),
            blurRadius: 16,
          ),
        ],
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: 96,
                height: 134,
                child: MobileBookCover(state: state, book: book, compact: true),
              ),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10,
                        vertical: 4,
                      ),
                      decoration: BoxDecoration(
                        color: Colors.white.withValues(alpha: .76),
                        borderRadius: BorderRadius.circular(999),
                      ),
                      child: Text(
                        '正在阅读 · $percent%',
                        style: t.mono.copyWith(
                          color: t.accent,
                          fontSize: 11,
                          letterSpacing: 0,
                        ),
                      ),
                    ),
                    const SizedBox(height: 10),
                    Text(
                      book.title,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: readingTypeface.copyWith(
                        color: t.ink,
                        fontSize: 22,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      '${book.author} · ${book.format}',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(color: t.muted, fontSize: 13),
                    ),
                    const SizedBox(height: 10),
                    Text(
                      book.currentPage != null
                          ? '第 ${book.currentPage} / ${book.totalPages ?? 18} 页'
                          : '尚未开始',
                      style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 16),
          ClipRRect(
            borderRadius: BorderRadius.circular(999),
            child: LinearProgressIndicator(
              value: progress == 0 ? 0.05 : progress,
              minHeight: 6,
              color: t.accent,
              backgroundColor: Colors.white.withValues(alpha: .75),
            ),
          ),
          const SizedBox(height: 14),
          FilledButton.icon(
            key: const Key('mobile-continue-reading'),
            style: FilledButton.styleFrom(
              padding: const EdgeInsets.symmetric(vertical: 13),
            ),
            onPressed: () => state.openBook(book),
            icon: const Icon(Icons.menu_book_rounded, size: 18),
            label: Text(book.currentPage == null ? '开始阅读' : '继续阅读'),
          ),
        ],
      ),
    );
  }

  Widget _avantGardeStatsStrip(MoyueThemeTokens t, _MobileReadingStats stats) =>
      Container(
        key: const Key('mobile-v3-stats-strip'),
        decoration: BoxDecoration(
          color: t.panel,
          border: Border.all(color: t.rule),
        ),
        child: IntrinsicHeight(
          child: Row(
            children: [
              Expanded(
                child: _statCell(
                  t,
                  '今日阅读',
                  '${stats.estimatedMinutes}',
                  'MIN',
                  valueKey: const Key('mobile-stat-minutes'),
                ),
              ),
              VerticalDivider(width: 1, color: t.rule),
              Expanded(
                child: _statCell(
                  t,
                  '阅读天数',
                  '${stats.activeDays}',
                  'DAY',
                  valueKey: const Key('mobile-stat-days'),
                ),
              ),
              VerticalDivider(width: 1, color: t.rule),
              Expanded(
                child: _statCell(
                  t,
                  '在读藏书',
                  '${stats.activeBooks}/${stats.totalBooks}',
                  'VOL',
                  valueKey: const Key('mobile-stat-books'),
                ),
              ),
            ],
          ),
        ),
      );

  Widget _statCell(
    MoyueThemeTokens t,
    String label,
    String value,
    String unit, {
    Key? valueKey,
  }) => Padding(
    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 14),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(label, style: TextStyle(color: t.muted, fontSize: 11)),
        const SizedBox(height: 6),
        Row(
          crossAxisAlignment: CrossAxisAlignment.baseline,
          textBaseline: TextBaseline.alphabetic,
          children: [
            Flexible(
              child: Text(
                value,
                key: valueKey,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: t.mono.copyWith(
                  color: t.ink,
                  fontSize: 20,
                  fontWeight: FontWeight.w700,
                  letterSpacing: -0.5,
                ),
              ),
            ),
            const SizedBox(width: 4),
            Text(unit, style: t.mono.copyWith(color: t.accent, fontSize: 9)),
          ],
        ),
      ],
    ),
  );

  Widget _editorialReadingRing(
    MoyueThemeTokens t,
    _MobileReadingStats stats,
  ) => MobileSurfaceCard(
    key: const Key('mobile-editorial-reading-ring'),
    child: Row(
      children: [
        SizedBox.square(
          dimension: 68,
          child: CustomPaint(
            painter: _ReadingRingPainter(
              progress: stats.goalProgress,
              track: t.rule,
              accent: t.accent,
            ),
            child: Center(
              child: Text(
                '${stats.goalPercent}%',
                key: const Key('mobile-stat-goal-percent'),
                style: t.mono.copyWith(
                  color: t.ink,
                  fontSize: 13,
                  fontWeight: FontWeight.w700,
                  letterSpacing: 0,
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 16),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                '今日阅读目标',
                style: TextStyle(
                  color: t.ink,
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 4),
              Text(
                '已读 ${stats.estimatedMinutes} 分钟 · 目标 ${stats.goalMinutes} 分钟',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: t.muted, fontSize: 13),
              ),
              const SizedBox(height: 4),
              Text(
                '活跃 ${stats.activeDays} 天 · 藏书 ${stats.totalBooks} 本 · 批注 ${stats.noteCount} 条',
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: t.mono.copyWith(color: t.accent, letterSpacing: 0),
              ),
            ],
          ),
        ),
      ],
    ),
  );

  Widget _dailyExcerpt(MoyueThemeTokens t) => MobileSurfaceCard(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Icon(Icons.format_quote_rounded, size: 16, color: t.accent),
            const SizedBox(width: 6),
            Text('每日书摘', style: t.mono.copyWith(color: t.muted)),
            const Spacer(),
            Text(
              '光的边界',
              style: readingTypeface.copyWith(color: t.muted, fontSize: 12),
            ),
          ],
        ),
        const SizedBox(height: 10),
        Text(
          demoPassages.first,
          style: readingTypeface.copyWith(
            color: t.ink,
            fontSize: 14,
            height: 1.72,
          ),
        ),
      ],
    ),
  );
}

class _MobileReadingStats {
  const _MobileReadingStats({
    required this.estimatedMinutes,
    required this.goalMinutes,
    required this.activeDays,
    required this.activeBooks,
    required this.totalBooks,
    required this.noteCount,
  });

  factory _MobileReadingStats.fromState(AppState state) {
    const goalMinutes = 45;
    var activeBooks = 0;
    var pagesRead = 0;
    final dayKeys = <String>{};

    for (final book in state.books) {
      var page = book.currentPage ?? 0;
      if (state.activeBook?.hash == book.hash && state.position != null) {
        page = math.max(page, state.position!.page + 1);
      }
      if (page > 0) {
        activeBooks += 1;
        pagesRead += page;
        if (book.updatedAtMs case final int ms when ms > 0) {
          final dt = DateTime.fromMillisecondsSinceEpoch(ms);
          dayKeys.add('${dt.year}-${dt.month}-${dt.day}');
        }
      }
    }

    final noteCount = state.notes.length;
    final estimatedMinutes = pagesRead == 0 && noteCount == 0
        ? 0
        : pagesRead * 2 + noteCount * 3;
    final activeDays = dayKeys.isNotEmpty
        ? dayKeys.length
        : (activeBooks > 0 || noteCount > 0 ? 1 : 0);

    return _MobileReadingStats(
      estimatedMinutes: estimatedMinutes,
      goalMinutes: goalMinutes,
      activeDays: activeDays,
      activeBooks: activeBooks,
      totalBooks: state.books.length,
      noteCount: noteCount,
    );
  }

  final int estimatedMinutes;
  final int goalMinutes;
  final int activeDays;
  final int activeBooks;
  final int totalBooks;
  final int noteCount;

  double get goalProgress =>
      goalMinutes <= 0 ? 0.0 : (estimatedMinutes / goalMinutes).clamp(0.0, 1.0);

  int get goalPercent => (goalProgress * 100).round();
}

class _RecentBookTile extends StatelessWidget {
  const _RecentBookTile({
    required this.state,
    required this.book,
    required this.onTap,
  });

  final AppState state;
  final LibraryBook book;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
      child: SizedBox(
        width: 96,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: MobileBookCover(state: state, book: book, compact: true),
            ),
            const SizedBox(height: 8),
            Text(
              book.title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                color: t.ink,
                fontSize: 13,
                fontWeight: FontWeight.w600,
              ),
            ),
            Text(
              book.author.isEmpty ? book.format : book.author,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: t.muted, fontSize: 11),
            ),
          ],
        ),
      ),
    );
  }
}

class _ReadingRingPainter extends CustomPainter {
  const _ReadingRingPainter({
    required this.progress,
    required this.track,
    required this.accent,
  });

  final double progress;
  final Color track;
  final Color accent;

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final radius = (size.shortestSide - 8) / 2;
    final bgPaint = Paint()
      ..color = track
      ..style = PaintingStyle.stroke
      ..strokeWidth = 6;
    canvas.drawCircle(center, radius, bgPaint);

    final fgPaint = Paint()
      ..color = accent
      ..style = PaintingStyle.stroke
      ..strokeWidth = 6
      ..strokeCap = StrokeCap.round;
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      -math.pi / 2,
      2 * math.pi * progress.clamp(0.0, 1.0),
      false,
      fgPaint,
    );
  }

  @override
  bool shouldRepaint(covariant _ReadingRingPainter old) =>
      old.progress != progress || old.track != track || old.accent != accent;
}
