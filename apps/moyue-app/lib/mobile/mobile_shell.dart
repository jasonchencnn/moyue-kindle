import 'dart:async';
import 'dart:ui';

import 'package:flutter/services.dart' show SystemNavigator;
import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import 'mobile_library_page.dart';
import 'mobile_reader_page.dart';
import 'mobile_sync_page.dart';
import 'mobile_today_page.dart';

/// Top-level sections hosted by the floating mobile index capsule.
enum MobileTab {
  today('01', '今日', Icons.auto_awesome_mosaic_outlined),
  library('02', '书库', Icons.auto_stories_outlined),
  sync('03', '同步与我', Icons.hub_outlined);

  const MobileTab(this.code, this.label, this.icon);

  final String code;
  final String label;
  final IconData icon;
}

/// Compatibility entry point referenced by [MoyueApp] and widget tests.
/// Delegates directly to the complete [MobileShell].
class MobileShellPlaceholder extends StatelessWidget {
  const MobileShellPlaceholder({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) => MobileShell(state: state);
}

/// Mobile adaptive shell covering M01–M06 across both v3 (avantGarde) and
/// v2 (editorial) themes with a minimal floating index capsule.
class MobileShell extends StatefulWidget {
  const MobileShell({super.key, required this.state});

  final AppState state;

  @override
  State<MobileShell> createState() => _MobileShellState();
}

class _MobileShellState extends State<MobileShell> {
  MobileTab _tab = MobileTab.today;
  Timer? _exitTimer;

  AppState get state => widget.state;

  @override
  void dispose() {
    _exitTimer?.cancel();
    super.dispose();
  }

  void _selectTab(MobileTab tab) {
    _disarmExit();
    setState(() => _tab = tab);
    if (tab == MobileTab.sync) {
      state.navigate(AppSection.account);
    } else if (state.section != AppSection.library) {
      state.navigate(AppSection.library);
    }
  }

  void _disarmExit() {
    _exitTimer?.cancel();
    _exitTimer = null;
  }

  /// Android system back: close the top route first, then leave the reader or
  /// a secondary tab, and only exit after a deliberate double press on 今日.
  Future<void> _handleSystemBack(bool didPop, Object? result) async {
    if (didPop || !mounted) return;
    final navigator = Navigator.of(context);
    if (navigator.canPop()) {
      await navigator.maybePop();
      return;
    }
    if (state.section == AppSection.reader) {
      _disarmExit();
      await state.closeBook();
      return;
    }
    if (state.section == AppSection.zlibrary) {
      _selectTab(MobileTab.library);
      return;
    }
    if (_tab != MobileTab.today) {
      _selectTab(MobileTab.today);
      return;
    }
    if (state.section != AppSection.library) {
      _disarmExit();
      state.navigate(AppSection.library);
      return;
    }
    _armExit();
  }

  void _armExit() {
    final messenger = ScaffoldMessenger.of(context);
    if (_exitTimer != null) {
      _disarmExit();
      unawaited(SystemNavigator.pop());
      return;
    }
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(
        const SnackBar(
          content: Text('再按一次退出墨阅'),
          duration: Duration(seconds: 2),
        ),
      );
    _exitTimer = Timer(const Duration(seconds: 2), _disarmExit);
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final media = MediaQuery.of(context);
    // The first layout of a book must already use the real screen.
    state.setScreenMetrics(
      media.size.width,
      media.size.height,
      media.devicePixelRatio,
      safeTop: media.viewPadding.top,
      safeBottom: media.viewPadding.bottom,
    );
    final inReader =
        state.section == AppSection.reader && state.activeBook != null;

    if (inReader) {
      return _systemBackScope(
        Scaffold(
          backgroundColor: state.paper.surface,
          body: MobileReaderPage(
            key: ValueKey(state.activeBook!.hash),
            state: state,
          ),
        ),
      );
    }

    final body = switch (_tab) {
      MobileTab.today => MobileTodayPage(
        state: state,
        onOpenSync: () => _selectTab(MobileTab.sync),
      ),
      MobileTab.library => MobileLibraryPage(state: state),
      MobileTab.sync => MobileSyncPage(state: state),
    };

    return _systemBackScope(
      Scaffold(
        backgroundColor: t.paper,
        body: SafeArea(
          child: Stack(
            children: [
              Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (state.transferStatus ??
                          (state.openingTitle == null
                              ? null
                              : '正在打开《${state.openingTitle}》…')
                      case final String status) ...[
                    const LinearProgressIndicator(
                      key: Key('mobile-progress-bar'),
                    ),
                    Padding(
                      padding: const EdgeInsets.all(8),
                      child: Text(status),
                    ),
                  ],
                  if (state.error case final String message)
                    _errorBanner(t, message),
                  Expanded(child: body),
                ],
              ),
              Positioned(
                left: MoyueSpace.md,
                right: MoyueSpace.md,
                bottom: 12,
                child: Center(child: _floatingIndexCapsule(t)),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _systemBackScope(Widget child) {
    if (Theme.of(context).platform != TargetPlatform.android) return child;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: _handleSystemBack,
      child: child,
    );
  }

  Widget _errorBanner(MoyueThemeTokens t, String message) => Material(
    color: t.panel,
    child: Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
      decoration: BoxDecoration(
        border: Border(bottom: BorderSide(color: t.rule)),
      ),
      child: Row(
        children: [
          Icon(Icons.info_outline, size: 16, color: t.accent),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              message,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: t.ink, fontSize: 12),
            ),
          ),
          IconButton(
            tooltip: '关闭提示',
            visualDensity: VisualDensity.compact,
            onPressed: state.dismissError,
            icon: const Icon(Icons.close, size: 16),
          ),
        ],
      ),
    ),
  );

  /// Minimal v3-style floating index capsule suspended above bottom safe area,
  /// adapting to v2 frosted floating glass when editorial theme is active.
  Widget _floatingIndexCapsule(MoyueThemeTokens t) {
    final row = Row(
      mainAxisSize: MainAxisSize.min,
      children: [for (final tab in MobileTab.values) _capsuleItem(t, tab)],
    );

    if (!t.editorial) {
      return Container(
        key: const Key('mobile-nav-capsule'),
        padding: const EdgeInsets.all(MoyueSpace.xs),
        decoration: BoxDecoration(
          color: t.console,
          border: Border.all(color: const Color(0xff2c2c30)),
          boxShadow: const [
            BoxShadow(
              color: Color(0x26000000),
              offset: Offset(0, 6),
              blurRadius: 16,
            ),
          ],
        ),
        child: row,
      );
    }

    return ClipRRect(
      key: const Key('mobile-nav-capsule'),
      borderRadius: BorderRadius.circular(999),
      child: BackdropFilter(
        filter: ImageFilter.blur(sigmaX: 18, sigmaY: 18),
        child: Container(
          padding: const EdgeInsets.all(MoyueSpace.xs),
          decoration: BoxDecoration(
            color: t.elevated.withValues(alpha: .88),
            borderRadius: BorderRadius.circular(999),
            border: Border.all(color: t.rule),
            boxShadow: const [
              BoxShadow(
                color: Color(0x140f172a),
                offset: Offset(0, 6),
                blurRadius: 16,
              ),
            ],
          ),
          child: row,
        ),
      ),
    );
  }

  Widget _capsuleItem(MoyueThemeTokens t, MobileTab tab) {
    final selected = _tab == tab;
    final activeBg = t.accent;
    final activeFg = t.editorial ? Colors.white : t.console;
    final inactiveFg = t.editorial
        ? t.muted
        : t.onConsole.withValues(alpha: .74);

    return Semantics(
      button: true,
      selected: selected,
      label: tab.label,
      child: InkWell(
        key: ValueKey('mobile-nav-${tab.name}'),
        onTap: () => _selectTab(tab),
        borderRadius: BorderRadius.circular(t.pillRadius),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 140),
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
          decoration: BoxDecoration(
            color: selected ? activeBg : Colors.transparent,
            borderRadius: BorderRadius.circular(t.pillRadius),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (!t.editorial)
                Padding(
                  padding: const EdgeInsets.only(right: 5),
                  child: Text(
                    tab.code,
                    style: t.mono.copyWith(
                      color: selected
                          ? activeFg
                          : t.accent.withValues(alpha: .85),
                      fontSize: 10,
                      letterSpacing: 0,
                    ),
                  ),
                )
              else
                Padding(
                  padding: const EdgeInsets.only(right: 5),
                  child: Icon(
                    tab.icon,
                    size: 15,
                    color: selected ? activeFg : inactiveFg,
                  ),
                ),
              Text(
                tab.label,
                style: TextStyle(
                  color: selected ? activeFg : inactiveFg,
                  fontSize: 12,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
