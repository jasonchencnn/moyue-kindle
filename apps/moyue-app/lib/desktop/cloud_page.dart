import 'package:material_ui/material_ui.dart';

import '../core/models.dart' show formatStorageBytes;
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/kindle_pair_panel.dart';
import '../widgets/unified_library.dart';

/// D04. 墨阅云 is the core service: it owns the unified library while local
/// folders and third-party sources stay auxiliary.
class CloudPage extends StatelessWidget {
  const CloudPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final canSync = state.isDemo || state.session != null;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(
        MoyueSpace.xl,
        MoyueSpace.lg,
        MoyueSpace.xl,
        MoyueSpace.xxl,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: 12,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text('墨阅云', style: t.pageTitle),
              Container(
                key: const Key('cloud-core-badge'),
                padding: const EdgeInsets.symmetric(
                  horizontal: 10,
                  vertical: 4,
                ),
                decoration: BoxDecoration(
                  color: t.accentSoft,
                  border: Border.all(color: t.accent.withValues(alpha: .35)),
                  borderRadius: BorderRadius.circular(t.pillRadius),
                ),
                child: Text(
                  '统一书库 · 核心服务',
                  style: t.mono.copyWith(color: t.accent, letterSpacing: 0),
                ),
              ),
            ],
          ),
          const SizedBox(height: MoyueSpace.sm),
          Text(
            '墨阅云统一承载本地与云端书籍、阅读进度和批注；其他来源仅作补充。',
            style: t.caption.copyWith(fontSize: 13),
          ),
          const SizedBox(height: MoyueSpace.lg),
          LayoutBuilder(
            builder: (context, constraints) {
              final leftColumn = Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _coreCloudCard(context, canSync),
                  const SizedBox(height: MoyueSpace.md),
                  Container(
                    key: const Key('desktop-pair-card'),
                    padding: const EdgeInsets.all(MoyueSpace.md),
                    decoration: BoxDecoration(
                      color: t.editorial ? t.elevated : t.panel,
                      border: Border.all(color: t.rule),
                      borderRadius: BorderRadius.circular(t.cardRadius),
                    ),
                    child: KindlePairPanel(state: state),
                  ),
                ],
              );
              final rightColumn = Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Expanded(child: Text('统一书库', style: t.sectionTitle)),
                      TextButton(
                        key: const Key('cloud-open-library'),
                        onPressed: () => state.navigate(AppSection.library),
                        child: const Text('打开书库'),
                      ),
                    ],
                  ),
                  const SizedBox(height: MoyueSpace.sm),
                  UnifiedLibraryStatusBar(state: state, prefix: 'cloud-'),
                  const SizedBox(height: 12),
                  ManagedLibraryCard(state: state),
                  const SizedBox(height: MoyueSpace.lg),
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          '扩展书源（辅助）',
                          style: t.cardTitle.copyWith(fontSize: 16),
                        ),
                      ),
                      Text(
                        '墨阅云优先',
                        style: t.mono.copyWith(
                          color: t.muted,
                          letterSpacing: 0,
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: MoyueSpace.xs),
                  Text(
                    '以下来源只是补充入口，书籍与进度最终归入墨阅云统一书库。',
                    style: t.caption,
                  ),
                  const SizedBox(height: 12),
                  const _Source(
                    icon: Icons.backup_outlined,
                    name: '坚果云',
                    detail: 'WebDAV 书库',
                    status: '未配置',
                  ),
                  const _Source(
                    icon: Icons.language,
                    name: '云书源',
                    detail: '在线书目与目录',
                    status: '未配置',
                  ),
                  _Source(
                    icon: Icons.local_library_outlined,
                    name: 'Z-Library',
                    detail: '端侧直连在线书库 · 点击管理入口',
                    status: state.zlibrarySession == null ? '未登录' : '已登录',
                    available: state.zlibrarySession != null,
                    onTap: () => state.navigate(AppSection.zlibrary),
                  ),
                ],
              );
              if (constraints.maxWidth < 820) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    leftColumn,
                    const SizedBox(height: MoyueSpace.lg),
                    rightColumn,
                  ],
                );
              }
              return Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(flex: 5, child: leftColumn),
                  const SizedBox(width: MoyueSpace.lg),
                  Expanded(flex: 6, child: rightColumn),
                ],
              );
            },
          ),
        ],
      ),
    );
  }

  Widget _coreCloudCard(BuildContext context, bool canSync) {
    final t = context.moyue;
    final quota = state.quota;
    final ratio = quota?.fraction ?? 0.0;
    return Container(
      key: const Key('desktop-cloud-core-card'),
      padding: const EdgeInsets.all(MoyueSpace.lg),
      decoration: BoxDecoration(
        color: t.console,
        borderRadius: BorderRadius.circular(t.editorial ? 20 : 0),
      ),
      child: DefaultTextStyle.merge(
        style: TextStyle(color: t.onConsole),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.cloud_outlined, size: 20, color: t.accent),
                const SizedBox(width: MoyueSpace.sm),
                const Expanded(
                  child: Text(
                    '墨阅云 · 核心书库',
                    style: TextStyle(fontWeight: FontWeight.w700),
                  ),
                ),
                if (state.isDemo)
                  Text(
                    '演示数据',
                    style: t.mono.copyWith(
                      color: t.onConsole.withValues(alpha: .72),
                      letterSpacing: 0,
                    ),
                  ),
              ],
            ),
            const SizedBox(height: MoyueSpace.lg),
            Text(
              quota == null ? '—' : formatStorageBytes(quota.usage),
              style: t.mono.copyWith(
                fontSize: 32,
                fontWeight: FontWeight.w700,
                letterSpacing: -0.5,
              ),
            ),
            const SizedBox(height: MoyueSpace.xs),
            Text(
              quota == null
                  ? '登录后查看容量'
                  : '总容量 ${formatStorageBytes(quota.quota)} · 剩余 ${formatStorageBytes(quota.remaining)}',
              style: TextStyle(
                color: t.onConsole.withValues(alpha: .78),
                fontSize: 13,
              ),
            ),
            const SizedBox(height: MoyueSpace.md),
            LinearProgressIndicator(
              value: ratio.toDouble(),
              minHeight: 4,
              color: t.accent,
              backgroundColor: t.onConsole.withValues(alpha: .2),
            ),
            const SizedBox(height: MoyueSpace.md),
            Row(
              children: [
                Icon(Icons.sync_rounded, size: 15, color: t.accent),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    '同步状态 · ${state.syncStatus}',
                    key: const Key('desktop-cloud-sync-status'),
                    style: t.mono.copyWith(color: t.onConsole),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 14),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                FilledButton.icon(
                  key: const Key('sync-now'),
                  onPressed: canSync && !state.syncing ? state.syncNow : null,
                  icon: const Icon(Icons.sync_rounded, size: 17),
                  label: Text(state.syncing ? '同步中' : '立即同步'),
                ),
                TextButton(
                  style: TextButton.styleFrom(foregroundColor: t.onConsole),
                  onPressed: !canSync || state.busy ? null : state.refreshQuota,
                  child: const Text('刷新用量'),
                ),
                OutlinedButton(
                  key: const Key('cloud-open-library-core'),
                  style: OutlinedButton.styleFrom(
                    foregroundColor: t.onConsole,
                    side: BorderSide(color: t.onConsole.withValues(alpha: .4)),
                  ),
                  onPressed: () => state.navigate(AppSection.library),
                  child: const Text('统一书库'),
                ),
              ],
            ),
            if (!canSync)
              TextButton(
                style: TextButton.styleFrom(foregroundColor: t.onConsole),
                onPressed: () => state.navigate(AppSection.account),
                child: const Text('前往登录'),
              ),
          ],
        ),
      ),
    );
  }
}

class _Source extends StatelessWidget {
  const _Source({
    required this.icon,
    required this.name,
    required this.detail,
    required this.status,
    this.available = false,
    this.onTap,
  });

  final IconData icon;
  final String name;
  final String detail;
  final String status;
  final bool available;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(t.controlRadius),
      child: Container(
        margin: EdgeInsets.only(bottom: t.editorial ? MoyueSpace.sm : 0),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
        decoration: BoxDecoration(
          color: t.editorial ? t.elevated : null,
          borderRadius: BorderRadius.circular(t.controlRadius),
          border: t.editorial
              ? Border.all(color: t.rule)
              : Border(bottom: BorderSide(color: t.rule)),
        ),
        child: Row(
          children: [
            Icon(icon, size: 18, color: t.muted),
            const SizedBox(width: 10),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    name,
                    style: const TextStyle(fontWeight: FontWeight.w700),
                  ),
                  Text(detail, style: TextStyle(color: t.muted, fontSize: 12)),
                ],
              ),
            ),
            const SizedBox(width: 8),
            Icon(Icons.circle, size: 6, color: available ? t.accent : t.muted),
            const SizedBox(width: 6),
            Text(
              status,
              style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
            ),
          ],
        ),
      ),
    );
  }
}
