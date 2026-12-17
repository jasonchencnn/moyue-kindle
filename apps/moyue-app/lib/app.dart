import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'desktop/desktop_shell.dart';
import 'mobile/mobile_shell.dart';
import 'state/app_state.dart';
import 'theme/moyue_theme.dart';

/// Installs shared state and routes adaptive desktop and mobile shells.
class MoyueApp extends StatefulWidget {
  const MoyueApp({super.key, required this.state, this.startupNotice});

  final AppState state;
  final String? startupNotice;

  @override
  State<MoyueApp> createState() => _MoyueAppState();
}

class _MoyueAppState extends State<MoyueApp> {
  @override
  void initState() {
    super.initState();
    unawaited(widget.state.initialize());
  }

  @override
  void didUpdateWidget(covariant MoyueApp oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.state != widget.state) unawaited(widget.state.initialize());
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.state,
    builder: (context, child) => MaterialApp(
      title: '墨阅',
      debugShowCheckedModeBanner: false,
      theme: moyueTheme(widget.state.themeStyle),
      home: LayoutBuilder(
        builder: (context, constraints) {
          final platform = Theme.of(context).platform;
          final mobile =
              platform == TargetPlatform.iOS ||
              platform == TargetPlatform.android ||
              (constraints.maxWidth < 768 && !widget.state.stealthEnabled);
          return mobile
              ? MobileShellPlaceholder(state: widget.state)
              : DesktopShell(
                  state: widget.state,
                  startupNotice: widget.startupNotice,
                );
        },
      ),
    ),
  );
}
