import 'package:material_ui/material_ui.dart';

import '../theme/moyue_theme.dart';

/// Status action shared by the desktop chrome and compact surfaces.
class SyncCapsule extends StatelessWidget {
  const SyncCapsule({
    super.key,
    required this.label,
    required this.onPressed,
    this.syncing = false,
  });

  final String label;
  final VoidCallback onPressed;
  final bool syncing;

  @override
  Widget build(BuildContext context) {
    final palette = context.moyue;
    return OutlinedButton.icon(
      onPressed: onPressed,
      style: OutlinedButton.styleFrom(
        foregroundColor: palette.ink,
        side: BorderSide(color: palette.rule),
        shape: const StadiumBorder(),
        minimumSize: const Size(0, 36),
        padding: const EdgeInsets.symmetric(horizontal: 12),
      ),
      icon: syncing
          ? SizedBox.square(
              dimension: 13,
              child: CircularProgressIndicator(
                strokeWidth: 1.5,
                color: palette.accent,
              ),
            )
          : Icon(Icons.circle, size: 7, color: palette.accent),
      label: Text(label, style: palette.mono.copyWith(letterSpacing: 0)),
    );
  }
}
