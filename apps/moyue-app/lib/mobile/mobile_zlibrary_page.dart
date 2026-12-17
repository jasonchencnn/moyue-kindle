import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/zlibrary_view.dart';

/// M07. Full-screen Z-Library shelf reached from the mobile library.
class MobileZLibraryPage extends StatelessWidget {
  const MobileZLibraryPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return Scaffold(
      backgroundColor: t.paper,
      body: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(8, 6, 16, 0),
              child: Row(
                children: [
                  IconButton(
                    key: const Key('mobile-zlibrary-back'),
                    tooltip: '返回书库',
                    onPressed: () => Navigator.of(context).maybePop(),
                    icon: const Icon(Icons.arrow_back, size: 20),
                  ),
                  const SizedBox(width: 4),
                  Expanded(
                    child: Text(
                      'Z-Library',
                      style: TextStyle(
                        color: t.ink,
                        fontSize: 18,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                  ),
                ],
              ),
            ),
            Expanded(
              child: SingleChildScrollView(
                key: const Key('mobile-zlibrary-scroll'),
                padding: const EdgeInsets.fromLTRB(20, 8, 20, 40),
                child: ZLibraryView(state: state, compact: true),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
