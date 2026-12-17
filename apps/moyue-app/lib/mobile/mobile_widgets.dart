import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../theme/moyue_theme.dart';
import '../state/app_state.dart';
import '../widgets/original_book_cover.dart';

const _mobileCoverPalette = [
  Color(0xff232428),
  Color(0xff333d47),
  Color(0xff3b473a),
  Color(0xff5f4a36),
  Color(0xff4d4952),
  Color(0xff4e4b43),
  Color(0xff343a40),
];

/// Returns a deterministic hardcover color derived from a book's hash.
Color mobileCoverColor(LibraryBook book) {
  final index =
      int.tryParse(book.hash.split('-').last) ??
      book.hash.codeUnits.fold<int>(0, (sum, unit) => sum + unit);
  return _mobileCoverPalette[index.abs() % _mobileCoverPalette.length];
}

/// Computes a normalized reading progress fraction in [0.0, 1.0].
double bookProgress(LibraryBook book) {
  final current = book.currentPage;
  final total = book.totalPages;
  if (current == null || total == null || total <= 0) return 0;
  return (current / total).clamp(0.0, 1.0);
}

/// Renders a CJK book title vertically for v3 exhibition posters and spines.
class VerticalBookTitle extends StatelessWidget {
  const VerticalBookTitle({
    super.key,
    required this.title,
    this.maxChars = 8,
    this.style,
  });

  final String title;
  final int maxChars;
  final TextStyle? style;

  @override
  Widget build(BuildContext context) {
    final chars = title.runes
        .take(maxChars)
        .map(String.fromCharCode)
        .join('\n');
    return Text(
      chars,
      textAlign: TextAlign.center,
      style: readingTypeface
          .copyWith(fontSize: 15, height: 1.15, fontWeight: FontWeight.w700)
          .merge(style),
    );
  }
}

/// Hardcover book jacket used across M01 and M02 in both v3 and v2 themes.
class MobileBookCover extends StatelessWidget {
  const MobileBookCover({
    super.key,
    required this.book,
    this.state,
    this.compact = false,
    this.showVerticalTitle = false,
  });

  final LibraryBook book;
  final AppState? state;
  final bool compact;
  final bool showVerticalTitle;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final radius = BorderRadius.circular(t.editorial ? 12 : 1);
    return DecoratedBox(
      decoration: BoxDecoration(
        color: mobileCoverColor(book),
        borderRadius: radius,
        border: Border.all(
          color: t.editorial
              ? Colors.white.withValues(alpha: .16)
              : const Color(0x33ffffff),
        ),
        boxShadow: [
          BoxShadow(
            color: Color(t.editorial ? 0x1e0f172a : 0x26000000),
            offset: const Offset(0, 6),
            blurRadius: t.editorial ? 14 : 8,
          ),
        ],
      ),
      child: ClipRRect(
        borderRadius: radius,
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
                    colors: [
                      Color(0xbd000000),
                      Color(0x22000000),
                      Color(0x9a000000),
                    ],
                    stops: [0.0, 0.48, 1.0],
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                  ),
                ),
              ),
              Align(
                alignment: Alignment.centerLeft,
                child: Container(
                  width: compact ? 6 : 9,
                  color: const Color(0x45000000),
                ),
              ),
              Padding(
                padding: EdgeInsets.fromLTRB(
                  compact ? 11 : 16,
                  compact ? 10 : 16,
                  compact ? 8 : 14,
                  compact ? 8 : 14,
                ),
                child: showVerticalTitle
                    ? Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            mainAxisAlignment: MainAxisAlignment.end,
                            children: [
                              Text(
                                book.format,
                                style: t.mono.copyWith(
                                  color: const Color(0xccffffff),
                                  fontSize: 10,
                                ),
                              ),
                              if (book.author.isNotEmpty)
                                Text(
                                  book.author,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                    color: Color(0xffe7e4dc),
                                    fontSize: 12,
                                  ),
                                ),
                            ],
                          ),
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 10,
                            ),
                            decoration: BoxDecoration(
                              color: const Color(0xb809090b),
                              border: Border.all(
                                color: const Color(0x44ffffff),
                              ),
                            ),
                            child: VerticalBookTitle(
                              title: book.title,
                              maxChars: 7,
                              style: const TextStyle(
                                color: Colors.white,
                                fontSize: 17,
                                height: 1.18,
                              ),
                            ),
                          ),
                        ],
                      )
                    : Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            book.title,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: readingTypeface.copyWith(
                              color: Colors.white,
                              fontSize: compact ? 14 : 18,
                              fontWeight: FontWeight.w700,
                              height: 1.2,
                            ),
                          ),
                          const SizedBox(height: 4),
                          Text(
                            book.author.isEmpty ? book.format : book.author,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: t.mono.copyWith(
                              color: const Color(0xffeee9df),
                              fontSize: 10,
                              letterSpacing: 0,
                            ),
                          ),
                          const Spacer(),
                          if (book.currentPage != null &&
                              book.totalPages != null)
                            Text(
                              '${(bookProgress(book) * 100).round()}%',
                              style: t.mono.copyWith(
                                color: Colors.white.withValues(alpha: .88),
                                fontSize: 10,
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

/// Theme-adaptive surface card (sharp 1px border in v3, soft glass card in v2).
class MobileSurfaceCard extends StatelessWidget {
  const MobileSurfaceCard({
    super.key,
    required this.child,
    this.padding = const EdgeInsets.all(16),
    this.dark = false,
  });

  final Widget child;
  final EdgeInsetsGeometry padding;
  final bool dark;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final bg = dark
        ? t.console
        : (t.editorial ? t.elevated.withValues(alpha: .94) : t.panel);
    final borderColor = dark
        ? (t.editorial ? t.rule : const Color(0xff27272a))
        : t.rule;
    return Container(
      padding: padding,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(t.editorial ? 18 : 0),
        border: Border.all(color: borderColor),
        boxShadow: t.editorial && !dark
            ? const [
                BoxShadow(
                  color: Color(0x0d0f172a),
                  offset: Offset(0, 4),
                  blurRadius: 14,
                ),
              ]
            : null,
      ),
      child: child,
    );
  }
}
