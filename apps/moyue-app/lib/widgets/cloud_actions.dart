import 'package:flutter/services.dart' show Clipboard, ClipboardData;
import 'package:material_ui/material_ui.dart';

import '../core/models.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import 'unified_library.dart';

/// Managed local library folder status, open/copy action, and manual reconcile.
class ManagedLibraryCard extends StatefulWidget {
  const ManagedLibraryCard({super.key, required this.state});

  final AppState state;

  @override
  State<ManagedLibraryCard> createState() => _ManagedLibraryCardState();
}

class _ManagedLibraryCardState extends State<ManagedLibraryCard> {
  String? _feedback;

  AppState get state => widget.state;

  Future<void> _openDirectory() async {
    final path = state.managedBooksPath;
    if (path == null || path.isEmpty) return;
    final opened = await state.openManagedBooksDirectory();
    if (!opened) {
      await Clipboard.setData(ClipboardData(text: path));
    }
    if (!mounted) return;
    setState(() {
      _feedback = opened ? '已在访达中打开本地书库目录' : '已复制本地书库路径';
    });
  }

  Future<void> _reconcile() async {
    setState(() => _feedback = null);
    await state.reconcileLibrary();
    if (!mounted) return;
    setState(() {
      _feedback = state.error == null
          ? '已完成对账：本地 ${state.localBookCount} 本 / 云端映射 ${state.mappedCloudBookCount} 本'
          : null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final path = state.managedBooksPath;
    return Container(
      key: const Key('managed-library-card'),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: t.editorial ? Colors.white.withValues(alpha: .72) : t.panel,
        borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
        border: Border.all(color: t.rule),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.folder_copy_outlined, size: 18, color: t.ink),
              const SizedBox(width: 8),
              const Expanded(
                child: Text(
                  '受管本地书库',
                  style: TextStyle(fontSize: 15, fontWeight: FontWeight.w700),
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Tooltip(
            message: path ?? '未启用受管目录',
            child: Text(
              path ?? (state.isDemo ? '演示模式（未启用受管本地目录）' : '默认应用数据目录/books'),
              key: const Key('managed-library-path'),
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
            ),
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 12,
            runSpacing: 4,
            children: [
              Text(
                '已关联本地书 ${state.localBookCount} 本',
                key: const Key('managed-local-count'),
                style: TextStyle(color: t.ink, fontSize: 12),
              ),
              Text(
                '已映射云端书 ${state.mappedCloudBookCount} 本',
                key: const Key('managed-cloud-count'),
                style: TextStyle(color: t.muted, fontSize: 12),
              ),
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              OutlinedButton.icon(
                key: const Key('open-managed-library-dir'),
                onPressed: state.isDemo || path == null || state.busy
                    ? null
                    : _openDirectory,
                icon: const Icon(Icons.folder_open_outlined, size: 16),
                label: const Text('打开本地书库目录'),
              ),
              OutlinedButton.icon(
                key: const Key('reconcile-library'),
                onPressed: state.isDemo || state.busy ? null : _reconcile,
                icon: const Icon(Icons.fact_check_outlined, size: 16),
                label: const Text('刷新/对账本地书库'),
              ),
            ],
          ),
          if (_feedback case final message?) ...[
            const SizedBox(height: 8),
            Semantics(
              liveRegion: true,
              child: Text(
                message,
                key: const Key('managed-library-feedback'),
                style: TextStyle(color: t.accent, fontSize: 12),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// Device-local settings for uploads to Moyue Cloud.
class CloudSyncSettings extends StatelessWidget {
  const CloudSyncSettings({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const Text('墨阅云同步设置'),
      SwitchListTile(
        title: const Text('自动同步至墨阅云'),
        subtitle: const Text('同步书籍文件和阅读进度'),
        value: state.autoSyncBooks,
        onChanged: state.busy ? null : state.setAutoSyncBooks,
      ),
      SwitchListTile(
        title: const Text('任意源书籍进度自动同步至墨阅云'),
        value: state.autoSyncProgress,
        onChanged: state.busy ? null : state.setAutoSyncProgress,
      ),
    ],
  );
}

/// Shows where a book is stored and the actions available for that copy.
class BookCloudActions extends StatelessWidget {
  const BookCloudActions({
    super.key,
    required this.state,
    required this.book,
    this.compact = false,
  });

  final AppState state;
  final LibraryBook book;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    if (state.isDemo) return const SizedBox.shrink();
    final placement = unifiedPlacement(state, book);
    final local = unifiedHasLocalCopy(state, book);
    final cloud = unifiedHasCloudCopy(state, book);
    final label = switch (placement) {
      UnifiedBookPlacement.synced => '已同步 · 本地与云端',
      UnifiedBookPlacement.cloudOnly => '仅云端 · 一键下载',
      UnifiedBookPlacement.localOnly => '仅本地 · 一键同步上云',
    };
    final icon = switch (placement) {
      UnifiedBookPlacement.synced => Icons.cloud_done_outlined,
      UnifiedBookPlacement.cloudOnly => Icons.cloud_download_outlined,
      UnifiedBookPlacement.localOnly => Icons.cloud_off_outlined,
    };
    final foreground = compact
        ? Colors.white
        : Theme.of(context).colorScheme.onSurface;
    final actions = <Widget>[
      if (state.canUseCloud && local)
        _ActionIcon(
          key: Key('cloud-upload-${book.hash}'),
          tooltip: '同步至墨阅云',
          icon: Icons.cloud_upload_outlined,
          color: foreground,
          onPressed: state.busy ? null : () => state.syncBook(book),
        ),
      if (state.canUseCloud && placement == UnifiedBookPlacement.cloudOnly)
        _ActionIcon(
          key: Key('cloud-download-${book.hash}'),
          tooltip: '下载到本地书库',
          icon: Icons.download_outlined,
          color: foreground,
          onPressed: state.busy || state.cloudBusy
              ? null
              : () => state.downloadBook(book),
        ),
      if (!compact && cloud && state.canUseCloud)
        _RemoveCloudButton(state: state, book: book, foreground: foreground),
    ];
    if (compact) {
      return Tooltip(
        message: label,
        child: Wrap(
          alignment: WrapAlignment.center,
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: 2,
          children: [
            Icon(icon, color: foreground, size: 15),
            ...actions,
          ],
        ),
      );
    }
    return Row(
      key: Key('cloud-status-${book.hash}'),
      children: [
        Icon(icon, size: 13, color: foreground),
        const SizedBox(width: 5),
        Expanded(
          child: Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: foreground, fontSize: 11),
          ),
        ),
        if (actions.isNotEmpty)
          Wrap(
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 2,
            children: actions,
          ),
      ],
    );
  }
}

class _ActionIcon extends StatelessWidget {
  const _ActionIcon({
    super.key,
    required this.tooltip,
    required this.icon,
    required this.color,
    required this.onPressed,
  });

  final String tooltip;
  final IconData icon;
  final Color color;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: tooltip,
    visualDensity: VisualDensity.compact,
    constraints: const BoxConstraints(minWidth: 26, minHeight: 26),
    padding: const EdgeInsets.all(3),
    color: color,
    iconSize: 16,
    onPressed: onPressed,
    icon: Icon(icon),
  );
}

class _RemoveCloudButton extends StatelessWidget {
  const _RemoveCloudButton({
    required this.state,
    required this.book,
    required this.foreground,
  });

  final AppState state;
  final LibraryBook book;
  final Color foreground;

  Future<void> _confirmAndRemove(BuildContext context) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('移除墨阅云书籍'),
        content: Text('《${book.title}》将从墨阅云书库移除。'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogContext, false),
            child: const Text('取消'),
          ),
          TextButton(
            onPressed: () => Navigator.pop(dialogContext, true),
            child: const Text('移除'),
          ),
        ],
      ),
    );
    if (confirmed == true && context.mounted) {
      await state.deleteCloudBook(book);
    }
  }

  @override
  Widget build(BuildContext context) => PopupMenuButton<String>(
    key: Key('cloud-remove-${book.hash}'),
    tooltip: '书籍云端操作',
    enabled: !state.busy,
    iconColor: foreground,
    iconSize: 16,
    padding: EdgeInsets.zero,
    onSelected: (_) => _confirmAndRemove(context),
    itemBuilder: (_) => const [
      PopupMenuItem(value: 'delete', child: Text('移除云端文件')),
    ],
  );
}

class ReaderCloudMenu extends StatelessWidget {
  const ReaderCloudMenu({super.key, required this.state, this.color});

  final AppState state;
  final Color? color;

  @override
  Widget build(BuildContext context) => PopupMenuButton<bool>(
    tooltip: '墨阅云进度',
    enabled: state.canUseCloud && !state.busy,
    icon: Icon(Icons.cloud_outlined, color: color),
    onSelected: (push) async {
      await (push ? state.pushReaderToCloud() : state.pullReaderProgress());
      if (state.readerSyncStatus case final String message
          when context.mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(message)));
      }
    },
    itemBuilder: (_) => const [
      PopupMenuItem(value: true, child: Text('推送至墨阅云')),
      PopupMenuItem(value: false, child: Text('从墨阅云拉取进度')),
    ],
  );
}
