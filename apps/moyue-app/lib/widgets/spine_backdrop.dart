import 'dart:typed_data';

import 'package:flutter/widgets.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import 'cover_palette.dart';

/// Paints a book's cover into a vertical spine: the cover is cropped to the
/// spine's tall shape, tinted with the colour extracted from it, and covered by
/// a scrim that keeps the white title readable. Books without a cover keep the
/// generated shelf colour.
class SpineBackdrop extends StatelessWidget {
  const SpineBackdrop({
    super.key,
    required this.state,
    required this.book,
    required this.fallbackColor,
    required this.child,
    this.imageKey,
  });

  final AppState state;
  final LibraryBook book;
  final Color fallbackColor;
  final Widget child;
  final Key? imageKey;

  @override
  Widget build(BuildContext context) => FutureBuilder<Uint8List?>(
    future: state.coverFor(book),
    builder: (context, snapshot) {
      final bytes = snapshot.data;
      if (bytes == null || bytes.isEmpty) {
        return ColoredBox(color: fallbackColor, child: child);
      }
      return _SpineCover(
        bytes: bytes,
        cacheKey:
            '${book.hash}|${book.localPath ?? ''}|${book.coverHash ?? ''}',
        fallbackColor: fallbackColor,
        imageKey: imageKey,
        child: child,
      );
    },
  );
}

class _SpineCover extends StatelessWidget {
  const _SpineCover({
    required this.bytes,
    required this.cacheKey,
    required this.fallbackColor,
    required this.child,
    this.imageKey,
  });

  final Uint8List bytes;
  final String cacheKey;
  final Color fallbackColor;
  final Widget child;
  final Key? imageKey;

  @override
  Widget build(BuildContext context) => FutureBuilder<Color?>(
    future: CoverPalette.of(cacheKey, bytes),
    builder: (context, snapshot) => Stack(
      fit: StackFit.expand,
      children: [
        ColoredBox(color: snapshot.data ?? fallbackColor),
        Image.memory(
          bytes,
          key: imageKey,
          fit: BoxFit.cover,
          alignment: Alignment.centerLeft,
          gaplessPlayback: true,
          filterQuality: FilterQuality.low,
          errorBuilder: (_, _, _) => const SizedBox.shrink(),
        ),
        const DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              colors: [Color(0x8c000000), Color(0x1a000000), Color(0x99000000)],
              stops: [0, .46, 1],
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
            ),
          ),
        ),
        child,
      ],
    ),
  );
}
