import 'package:material_ui/material_ui.dart';

import '../core/reader_tools.dart';
import '../state/app_state.dart';

/// Shared five-color palette. Each swatch has a text label for assistive input.
class HighlightPalette extends StatelessWidget {
  const HighlightPalette({super.key, required this.onSelected, this.selected});

  final ValueChanged<ReaderHighlight> onSelected;
  final String? selected;

  @override
  Widget build(BuildContext context) => Wrap(
    children: [
      for (final color in ReaderHighlight.values)
        IconButton(
          key: ValueKey('highlight-${color.name}'),
          tooltip: color.label,
          isSelected: selected == color.code,
          onPressed: () => onSelected(color),
          icon: Icon(Icons.circle, color: color.color, size: 22),
          selectedIcon: Icon(Icons.check_circle, color: color.color, size: 22),
        ),
    ],
  );
}

/// Highlights one horizontal band without taking any text or page gestures.
class ReadingRuler extends StatelessWidget {
  const ReadingRuler({super.key, required this.fraction, required this.tint});

  final double fraction;
  final Color tint;

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: Align(
      alignment: Alignment(0, fraction * 2 - 1),
      child: Container(
        key: const Key('reading-ruler'),
        height: 52,
        decoration: BoxDecoration(
          color: tint.withValues(alpha: .10),
          border: Border.symmetric(
            horizontal: BorderSide(color: tint.withValues(alpha: .36)),
          ),
        ),
      ),
    ),
  );
}

/// Toggle the synced bookmark at the active reading position.
class ReaderBookmarkButton extends StatelessWidget {
  const ReaderBookmarkButton({super.key, required this.state, this.color});

  final AppState state;
  final Color? color;

  @override
  Widget build(BuildContext context) => IconButton(
    key: const Key('reader-bookmark'),
    tooltip: state.currentBookmark == null ? '添加书签' : '移除书签',
    color: color,
    onPressed: state.busy ? null : state.toggleBookmark,
    icon: Icon(
      state.currentBookmark == null ? Icons.bookmark_border : Icons.bookmark,
    ),
  );
}
