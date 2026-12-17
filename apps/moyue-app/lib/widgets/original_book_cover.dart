import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';

/// Displays the embedded or cloud cover and retains the shelf's typeset fallback.
class OriginalBookCover extends StatelessWidget {
  const OriginalBookCover({
    super.key,
    required this.state,
    required this.book,
    required this.fallback,
  });

  final AppState? state;
  final LibraryBook book;
  final Widget fallback;

  @override
  Widget build(BuildContext context) {
    final app = state;
    if (app == null || app.isDemo) return fallback;
    return FutureBuilder<Uint8List?>(
      future: app.coverFor(book),
      builder: (context, snapshot) {
        final bytes = snapshot.data;
        if (bytes == null || bytes.isEmpty) return fallback;
        return Image.memory(
          bytes,
          fit: BoxFit.cover,
          width: double.infinity,
          height: double.infinity,
          gaplessPlayback: true,
          errorBuilder: (_, _, _) => fallback,
        );
      },
    );
  }
}
