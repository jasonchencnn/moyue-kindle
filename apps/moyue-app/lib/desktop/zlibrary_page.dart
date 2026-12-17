import 'package:flutter/widgets.dart';

import '../state/app_state.dart';
import '../widgets/zlibrary_view.dart';

/// D07. Desktop wrapper for the device-side Z-Library shelf.
class ZLibraryPage extends StatelessWidget {
  const ZLibraryPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
    padding: const EdgeInsets.fromLTRB(36, 34, 36, 42),
    child: ZLibraryView(state: state),
  );
}
