import 'dart:async';
import 'dart:ui';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/kindle_pair_panel.dart';
import '../widgets/sync_capsule.dart';
import 'account_page.dart';
import 'cloud_page.dart';
import 'library_page.dart';
import 'reader_command_palette.dart';
import 'reader_page.dart';
import 'reader_parallel.dart';
import 'studio_page.dart';
import 'zlibrary_page.dart';

/// Desktop chrome, section routing and window-level reading shortcuts.
class DesktopShell extends StatefulWidget {
  const DesktopShell({super.key, required this.state, this.startupNotice});

  final AppState state;
  final String? startupNotice;

  @override
  State<DesktopShell> createState() => _DesktopShellState();
}

class _DesktopShellState extends State<DesktopShell> {
  final _searchFocus = FocusNode(debugLabel: 'Global library search');
  final _shellFocus = FocusNode(debugLabel: 'Desktop keyboard commands');
  final _search = TextEditingController();
  final _readerSearchFocus = FocusNode(debugLabel: 'Search in book');
  bool _paletteOpen = false;
  bool _searching = false;
  bool _hideStartupNotice = false;
  AppSection _beforeSearch = AppSection.library;

  AppState get state => widget.state;

  void _openSearch() {
    if (!_searching) {
      _beforeSearch = state.section;
      setState(() => _searching = true);
      _search.text = state.query;
      state.navigate(AppSection.library);
    }
    _searchFocus.requestFocus();
  }

  void _closeSearch({bool returnToSection = false}) {
    if (!_searching) return;
    setState(() => _searching = false);
    _search.clear();
    state.setQuery('');
    _shellFocus.requestFocus();
    if (returnToSection) state.navigate(_beforeSearch);
  }

  void _navigate(AppSection section) {
    _closeSearch();
    state.navigate(section);
    _shellFocus.requestFocus();
  }

  @override
  void initState() {
    super.initState();
    FocusManager.instance.addEarlyKeyEventHandler(_routeShortcut);
    AppState.windowStealth.onRestored(() => state.onNativeBossRestore());
  }

  void _openReaderSearch() {
    if (state.stealthEnabled || state.bossHidden) return;
    state.setReaderSidebarTab(3);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && state.section == AppSection.reader) {
        _readerSearchFocus.requestFocus();
      }
    });
  }

  Future<void> _openCommandPalette() async {
    if (_paletteOpen || state.bossHidden) return;
    final modifier = Theme.of(context).platform == TargetPlatform.macOS
        ? '⌘'
        : 'Ctrl+';
    final commands = <ReaderCommand>[
      if (!state.stealthEnabled) ...[
        (
          label: '切换侧边目录',
          shortcut: 'S / [',
          keywords: 'sidebar toc',
          action: state.toggleReaderSidebar,
        ),
        (
          label: '切换主导航',
          shortcut: '',
          keywords: 'navigation',
          action: state.toggleReaderNavigation,
        ),
        (
          label: '切换笔记与词典',
          shortcut: 'N',
          keywords: 'notebook dictionary',
          action: () => state.setAssistOpen(!state.assistOpen),
        ),
        (
          label: state.secondaryReader == null ? '双书对照' : '关闭双书对照',
          shortcut: '',
          keywords: 'parallel read split',
          action: () => toggleParallelReader(context, state),
        ),
        (
          label: '打开书内搜索',
          shortcut: '${modifier}F',
          keywords: 'find search',
          action: _openReaderSearch,
        ),
      ],
      (
        label: state.tts.active ? '停止朗读' : '系统朗读',
        shortcut: 'T',
        keywords: 'tts read aloud',
        action: state.toggleReadAloud,
      ),
      (
        label: state.stealthEnabled ? '退出摸鱼模式' : '开启摸鱼模式',
        shortcut: 'M / $modifier⇧M',
        keywords: 'stealth fish',
        action: () => state.setStealthEnabled(!state.stealthEnabled),
      ),
      (
        label: '老板键',
        shortcut: 'Esc',
        keywords: 'boss hide',
        action: () async {
          await state.setStealthEnabled(true);
          if (!state.bossHidden) await state.toggleBoss();
        },
      ),
      (
        label: '切换阅读标尺',
        shortcut: 'R',
        keywords: 'ruler focus',
        action: state.toggleDesktopRuler,
      ),
      if (state.desktopRuler)
        (
          label: '切换标尺鼠标跟随',
          shortcut: '',
          keywords: 'ruler mouse',
          action: state.flipRulerTracking,
        ),
      (
        label: '切换主题',
        shortcut: '',
        keywords: 'theme paper',
        action: () {
          final choices = ReaderPaper.values;
          state.setPaper(choices[(state.paper.index + 1) % choices.length]);
        },
      ),
      (
        label: '上一页',
        shortcut: '←',
        keywords: 'previous page',
        action: () => state.turnPage(-1),
      ),
      (
        label: '下一页',
        shortcut: '→ / 空格',
        keywords: 'next page',
        action: () => state.turnPage(1),
      ),
      (
        label: state.currentBookmark == null ? '添加书签' : '移除书签',
        shortcut: 'B',
        keywords: 'bookmark',
        action: state.toggleBookmark,
      ),
    ];
    _paletteOpen = true;
    try {
      final command = await showDialog<ReaderCommand>(
        context: context,
        builder: (context) => ReaderCommandPalette(commands: commands),
      );
      if (mounted && command != null && state.section == AppSection.reader) {
        _shellFocus.requestFocus();
        command.action();
      }
    } finally {
      _paletteOpen = false;
    }
  }

  KeyEventResult _routeShortcut(KeyEvent event) {
    if (ModalRoute.isCurrentOf(context) != true) return KeyEventResult.ignored;
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final keyboard = HardwareKeyboard.instance;
    final modified = keyboard.isMetaPressed || keyboard.isControlPressed;
    final reader = state.section == AppSection.reader;
    final focused = FocusManager.instance.primaryFocus?.context;
    final editor = focused?.widget is EditableText
        ? focused?.widget as EditableText
        : focused?.findAncestorWidgetOfExactType<EditableText>();
    final editing = editor != null && !editor.readOnly;

    if (event is KeyDownEvent) {
      if (key == LogicalKeyboardKey.escape) {
        if (_searching) {
          _closeSearch(returnToSection: true);
        } else if (reader && state.stealthEnabled) {
          unawaited(state.toggleBoss());
        } else if (reader && _readerSearchFocus.hasFocus) {
          _shellFocus.requestFocus();
        } else if (reader && state.assistOpen) {
          state.setAssistOpen(false);
          _shellFocus.requestFocus();
        } else if (reader) {
          unawaited(state.closeBook());
          _shellFocus.requestFocus();
        } else {
          return KeyEventResult.ignored;
        }
        return KeyEventResult.handled;
      }
      if (modified && key == LogicalKeyboardKey.keyF && !state.stealthEnabled) {
        if (reader) {
          _openReaderSearch();
        } else {
          _openSearch();
        }
        return KeyEventResult.handled;
      }
      if (reader && modified) {
        if (key == LogicalKeyboardKey.keyM && keyboard.isShiftPressed) {
          unawaited(state.setStealthEnabled(!state.stealthEnabled));
          return KeyEventResult.handled;
        }
        if (key == LogicalKeyboardKey.keyK ||
            (key == LogicalKeyboardKey.keyP && keyboard.isShiftPressed)) {
          unawaited(_openCommandPalette());
          return KeyEventResult.handled;
        }
      }
      if (reader &&
          !editing &&
          !modified &&
          !keyboard.isAltPressed &&
          !state.bossHidden) {
        final action = switch (key) {
          LogicalKeyboardKey.keyS || LogicalKeyboardKey.bracketLeft
              when !state.stealthEnabled =>
            state.toggleReaderSidebar,
          LogicalKeyboardKey.keyN when !state.stealthEnabled =>
            () => state.setAssistOpen(!state.assistOpen),
          LogicalKeyboardKey.keyM => () => state.setStealthEnabled(
            !state.stealthEnabled,
          ),
          LogicalKeyboardKey.keyR => state.toggleDesktopRuler,
          LogicalKeyboardKey.keyB => state.toggleBookmark,
          LogicalKeyboardKey.keyT => state.toggleReadAloud,
          _ => null,
        };
        if (action != null) {
          action();
          return KeyEventResult.handled;
        }
      }
    }
    if (!reader || editing || modified || state.bossHidden) {
      return KeyEventResult.ignored;
    }
    final delta = switch (key) {
      LogicalKeyboardKey.arrowLeft ||
      LogicalKeyboardKey.arrowUp ||
      LogicalKeyboardKey.pageUp => -1,
      LogicalKeyboardKey.arrowRight ||
      LogicalKeyboardKey.arrowDown ||
      LogicalKeyboardKey.pageDown ||
      LogicalKeyboardKey.space => 1,
      _ => 0,
    };
    if (delta == 0) return KeyEventResult.ignored;
    if (keyboard.isAltPressed) {
      if (!state.desktopRuler ||
          (key != LogicalKeyboardKey.arrowUp &&
              key != LogicalKeyboardKey.arrowDown)) {
        return KeyEventResult.ignored;
      }
      state.moveDesktopRuler(
        state.desktopRulerPosition + delta * .035,
        manual: true,
      );
    } else {
      unawaited(state.turnPage(delta));
    }
    return KeyEventResult.handled;
  }

  /// Opens the prominent Kindle pairing entry from the account area without
  /// leaving the current page.
  Future<void> _openPairDialog() async {
    if (state.bossHidden) return;
    final t = context.moyue;
    await showDialog<void>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        key: const Key('pair-kindle-dialog'),
        backgroundColor: t.elevated,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.cardRadius),
          side: BorderSide(color: t.rule),
        ),
        title: Text('配对 Kindle', style: t.sectionTitle),
        content: SizedBox(
          width: 420,
          child: SingleChildScrollView(child: KindlePairPanel(state: state)),
        ),
        actions: [
          TextButton(
            key: const Key('pair-kindle-dialog-cloud'),
            onPressed: () {
              Navigator.pop(dialogContext);
              _navigate(AppSection.cloud);
            },
            child: const Text('前往墨阅云'),
          ),
          FilledButton(
            key: const Key('pair-kindle-dialog-close'),
            onPressed: () => Navigator.pop(dialogContext),
            child: const Text('完成'),
          ),
        ],
      ),
    );
  }

  Future<void> _importBook() async {
    try {
      final types = state.isDemo
          ? const XTypeGroup(
              label: 'TXT',
              extensions: ['txt'],
              uniformTypeIdentifiers: ['public.plain-text'],
            )
          : const XTypeGroup(
              label: 'EPUB / FB2 / TXT',
              extensions: ['epub', 'fb2', 'txt'],
              uniformTypeIdentifiers: [
                'org.idpf.epub-container',
                'public.xml',
                'public.plain-text',
              ],
            );
      final file = await openFile(acceptedTypeGroups: [types]);
      if (file == null || !mounted) return;
      await state.importBook(file.path);
    } catch (_) {
      if (!mounted) return;
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(const SnackBar(content: Text('无法打开文件选择器')));
    }
  }

  @override
  void dispose() {
    FocusManager.instance.removeEarlyKeyEventHandler(_routeShortcut);
    AppState.windowStealth.onRestored(null);
    _readerSearchFocus.dispose();
    _searchFocus.dispose();
    _shellFocus.dispose();
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    if (_searching && state.section != AppSection.library) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && state.section != AppSection.library) _closeSearch();
      });
    }
    final page = switch (state.section) {
      AppSection.library => LibraryPage(state: state),
      AppSection.reader => ReaderPage(
        state: state,
        searchFocus: _readerSearchFocus,
        openPalette: _openCommandPalette,
      ),
      AppSection.cloud => CloudPage(state: state),
      AppSection.zlibrary => ZLibraryPage(state: state),
      AppSection.account => AccountPage(state: state),
      AppSection.studio => StudioPage(state: state),
    };

    final reading = state.section == AppSection.reader;
    final stealth = reading && state.stealthEnabled;
    return Focus(
      focusNode: _shellFocus,
      autofocus: true,
      child: Scaffold(
        backgroundColor: stealth && !state.bossHidden
            ? Colors.transparent
            : null,
        body: state.bossHidden
            ? Center(
                child: TextButton(
                  key: const Key('boss-restore'),
                  onPressed: state.toggleBoss,
                  child: const Text('恢复窗口（Esc）'),
                ),
              )
            : SafeArea(
                child: Column(
                  children: [
                    if (!stealth && (!reading || state.readerNavigationOpen))
                      _topbar(t),
                    if (state.transferStatus ??
                            (state.openingTitle == null
                                ? null
                                : '正在打开《${state.openingTitle}》…')
                        case final String status when !stealth) ...[
                      const LinearProgressIndicator(),
                      Padding(
                        padding: const EdgeInsets.all(8),
                        child: Text(status),
                      ),
                    ],
                    if (state.error case final String error when !stealth)
                      _notice(error, state.dismissError),
                    if (!stealth &&
                        !_hideStartupNotice &&
                        widget.startupNotice != null)
                      _notice(
                        widget.startupNotice!,
                        () => setState(() => _hideStartupNotice = true),
                      ),
                    Expanded(child: page),
                  ],
                ),
              ),
      ),
    );
  }

  Widget _notice(String message, VoidCallback dismiss) {
    final t = context.moyue;
    return Material(
      color: t.panel,
      child: DecoratedBox(
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: t.rule)),
        ),
        child: Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: MoyueSpace.lg,
            vertical: MoyueSpace.xs,
          ),
          child: Row(
            children: [
              Icon(Icons.info_outline, size: 16, color: t.accent),
              const SizedBox(width: MoyueSpace.sm),
              Expanded(
                child: Text(
                  message,
                  style: t.body.copyWith(fontSize: 13),
                ),
              ),
              IconButton(
                tooltip: '关闭提示',
                visualDensity: VisualDensity.compact,
                onPressed: dismiss,
                icon: const Icon(Icons.close, size: 18),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _topbar(MoyueThemeTokens t) {
    final width = MediaQuery.sizeOf(context).width;
    final narrow = width < 960;
    final controls = Padding(
      padding: EdgeInsets.symmetric(
        horizontal: narrow ? MoyueSpace.md : MoyueSpace.lg,
      ),
      child: SizedBox(
        height: 64,
        child: Row(
          children: [
            InkWell(
              onTap: () => _navigate(AppSection.library),
              borderRadius: BorderRadius.circular(t.controlRadius),
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: MoyueSpace.xs,
                  vertical: MoyueSpace.sm,
                ),
                child: Text(
                  '墨阅',
                  style: TextStyle(
                    color: t.ink,
                    fontSize: 22,
                    fontWeight: FontWeight.w900,
                    letterSpacing: -0.5,
                  ),
                ),
              ),
            ),
            SizedBox(width: narrow ? MoyueSpace.md : MoyueSpace.lg),
            if (_searching)
              Expanded(
                child: SizedBox(
                  height: 40,
                  child: TextField(
                    key: const Key('global-search'),
                    controller: _search,
                    focusNode: _searchFocus,
                    onChanged: state.setQuery,
                    decoration: InputDecoration(
                      hintText: '搜索书名、作者或标签',
                      prefixIcon: const Icon(Icons.search, size: 18),
                      suffixIcon: IconButton(
                        tooltip: '关闭搜索',
                        onPressed: () => _closeSearch(returnToSection: true),
                        icon: const Icon(Icons.close, size: 18),
                      ),
                      contentPadding: const EdgeInsets.symmetric(vertical: 8),
                    ),
                  ),
                ),
              )
            else ...[
              _nav(AppSection.library, Icons.auto_stories_outlined, '书库'),
              if (state.activeBook != null) ...[
                const SizedBox(width: MoyueSpace.xs),
                _nav(
                  AppSection.reader,
                  Icons.chrome_reader_mode_outlined,
                  '阅读',
                ),
              ],
              const SizedBox(width: MoyueSpace.xs),
              _nav(AppSection.cloud, Icons.cloud_outlined, '墨阅云'),
              // Narrow windows reach Z-Library from the 墨阅云 sources list.
              if (width >= 1120) ...[
                const SizedBox(width: MoyueSpace.xs),
                _nav(
                  AppSection.zlibrary,
                  Icons.local_library_outlined,
                  'Z-Library',
                ),
              ],
              const SizedBox(width: MoyueSpace.xs),
              _nav(AppSection.account, Icons.person_outline, '墨阅账号'),
              // Wide windows get a labelled entry; narrow ones keep the
              // 墨阅云 page panel and only show the compact shortcut.
              if (width >= 900) ...[
                const SizedBox(width: MoyueSpace.xs),
                if (width >= 1100)
                  TextButton.icon(
                    key: const Key('pair-kindle-shortcut'),
                    onPressed: state.bossHidden ? null : _openPairDialog,
                    icon: const Icon(Icons.qr_code_2, size: 16),
                    label: const Text('配对 Kindle'),
                    style: TextButton.styleFrom(
                      foregroundColor: t.ink,
                      padding: const EdgeInsets.symmetric(horizontal: 10),
                    ),
                  )
                else
                  IconButton(
                    key: const Key('pair-kindle-shortcut'),
                    tooltip: '配对 Kindle',
                    visualDensity: VisualDensity.compact,
                    onPressed: state.bossHidden ? null : _openPairDialog,
                    icon: const Icon(Icons.qr_code_2, size: 18),
                  ),
              ],
              const SizedBox(width: MoyueSpace.xs),
              _nav(AppSection.studio, Icons.tune, '外观工作室'),
              const Spacer(),
              if (state.section == AppSection.library)
                IconButton(
                  key: const Key('import-book'),
                  tooltip: '导入本地书籍',
                  onPressed: state.busy ? null : _importBook,
                  icon: const Icon(Icons.add, size: 20),
                ),
              IconButton(
                tooltip: '全局搜索',
                onPressed: _openSearch,
                icon: const Icon(Icons.search, size: 20),
              ),
              const SizedBox(width: MoyueSpace.sm),
              SyncCapsule(
                label: state.syncStatus,
                syncing: state.syncing,
                onPressed: () => _navigate(AppSection.cloud),
              ),
            ],
          ],
        ),
      ),
    );

    if (!t.editorial) {
      return DecoratedBox(
        decoration: BoxDecoration(
          color: t.paper,
          border: Border(bottom: BorderSide(color: t.rule)),
        ),
        child: controls,
      );
    }
    return Padding(
      padding: EdgeInsets.fromLTRB(
        narrow ? MoyueSpace.md : MoyueSpace.lg,
        12,
        narrow ? MoyueSpace.md : MoyueSpace.lg,
        MoyueSpace.sm,
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(20),
        child: BackdropFilter(
          filter: ImageFilter.blur(sigmaX: 18, sigmaY: 18),
          child: DecoratedBox(
            decoration: BoxDecoration(
              borderRadius: BorderRadius.circular(20),
              border: Border.all(color: t.rule),
              color: t.elevated.withValues(alpha: .82),
            ),
            child: controls,
          ),
        ),
      ),
    );
  }

  Widget _nav(AppSection section, IconData icon, String label) {
    final selected = state.section == section;
    final t = context.moyue;
    final narrow = MediaQuery.sizeOf(context).width < 960;
    final button = TextButton.icon(
      key: ValueKey('nav-${section.name}'),
      icon: Icon(
        icon,
        size: 16,
        color: selected ? t.accent : t.muted,
      ),
      label: Text(
        label,
        style: TextStyle(
          fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
        ),
      ),
      style: TextButton.styleFrom(
        foregroundColor: selected && t.editorial ? t.accent : t.ink,
        backgroundColor: selected ? t.panel : null,
        padding: EdgeInsets.symmetric(
          horizontal: narrow ? MoyueSpace.sm : 12,
          vertical: MoyueSpace.sm,
        ),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.controlRadius),
        ),
      ),
      onPressed: () => _navigate(section),
    );
    return Semantics(selected: selected, child: button);
  }
}
