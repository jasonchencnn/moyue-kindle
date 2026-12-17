import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../core/models.dart' show formatStorageBytes;
import '../theme/moyue_theme.dart';
import '../widgets/cloud_actions.dart';
import '../widgets/kindle_pair_panel.dart';
import '../widgets/account_form.dart';
import '../widgets/unified_library.dart';
import 'mobile_widgets.dart';

/// M06. Moyue account, cloud quota, and cross-device sync.
class MobileSyncPage extends StatelessWidget {
  const MobileSyncPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    return SingleChildScrollView(
      key: const Key('mobile-sync-scroll'),
      padding: const EdgeInsets.fromLTRB(20, MoyueSpace.md, 20, 112),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _header(t),
          const SizedBox(height: 16),
          UnifiedLibraryStatusBar(
            state: state,
            prefix: 'mobile-sync-',
            compact: true,
          ),
          const SizedBox(height: 16),
          _accountCard(t),
          const SizedBox(height: 16),
          _cloudQuotaCard(t),
          const SizedBox(height: 16),
          MobileSurfaceCard(
            key: const Key('mobile-pair-card'),
            child: KindlePairPanel(state: state),
          ),
          const SizedBox(height: 16),
          ManagedLibraryCard(state: state),
          if (!state.isDemo) CloudSyncSettings(state: state),
          const SizedBox(height: 16),
          _topologyCard(t),
        ],
      ),
    );
  }

  Widget _header(MoyueThemeTokens t) => Row(
    children: [
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              '同步与我',
              style: TextStyle(
                color: t.ink,
                fontSize: 24,
                fontWeight: FontWeight.w900,
                letterSpacing: -0.5,
              ),
            ),
            const SizedBox(height: 2),
            Text(
              '使用同一墨阅账号同步多端阅读数据',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: t.muted, fontSize: 12),
            ),
          ],
        ),
      ),
      const SizedBox(width: 8),
      InkWell(
        key: const Key('mobile-sync-theme-toggle'),
        onTap: () => state.setThemeStyle(
          t.editorial ? MoyueThemeStyle.avantGarde : MoyueThemeStyle.editorial,
        ),
        borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
          decoration: BoxDecoration(
            color: t.panel,
            borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
            border: Border.all(color: t.rule),
          ),
          child: Text(
            t.editorial ? 'v2 流光' : 'v3 曜石',
            style: t.mono.copyWith(color: t.accent, letterSpacing: 0),
          ),
        ),
      ),
    ],
  );

  Widget _accountCard(MoyueThemeTokens t) {
    final session = state.session;
    return MobileSurfaceCard(
      key: const Key('mobile-account-card'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Container(
                width: 40,
                height: 40,
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: session != null ? t.accent : t.console,
                  borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
                ),
                child: Text(
                  session != null ? '墨' : '客',
                  style: readingTypeface.copyWith(
                    color: session != null
                        ? (t.editorial ? Colors.white : t.console)
                        : t.onConsole,
                    fontSize: 18,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      session != null
                          ? (session.email ?? session.userId)
                          : '墨阅账号',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        color: t.ink,
                        fontSize: 15,
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      session != null
                          ? '已登录 · 多端进度自动同步'
                          : (state.isDemo ? '本地演示模式' : '登录或注册后同步书库与阅读批注'),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(color: t.muted, fontSize: 12),
                    ),
                  ],
                ),
              ),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                decoration: BoxDecoration(
                  color: (session != null ? t.accent : t.muted).withValues(
                    alpha: .14,
                  ),
                  borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
                ),
                child: Text(
                  session != null ? 'ONLINE' : 'LOCAL',
                  style: t.mono.copyWith(
                    color: session != null ? t.accent : t.muted,
                    fontSize: 10,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 14),
          AccountForm(state: state),
        ],
      ),
    );
  }

  Widget _cloudQuotaCard(MoyueThemeTokens t) {
    final quota = state.quota;
    final ratio = quota?.fraction ?? 0.0;
    final canSync = state.isDemo || state.session != null;
    final fg = t.editorial ? t.ink : t.onConsole;
    final subFg = fg.withValues(alpha: .72);

    return MobileSurfaceCard(
      key: const Key('mobile-quota-card'),
      dark: !t.editorial,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.cloud_outlined, size: 18, color: t.accent),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  '墨阅云空间',
                  style: TextStyle(
                    color: fg,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              Text(
                state.syncStatus,
                style: t.mono.copyWith(color: subFg, letterSpacing: 0),
              ),
            ],
          ),
          const SizedBox(height: 14),
          Row(
            crossAxisAlignment: CrossAxisAlignment.baseline,
            textBaseline: TextBaseline.alphabetic,
            children: [
              Text(
                quota == null ? '—' : formatStorageBytes(quota.usage),
                style: t.mono.copyWith(
                  color: fg,
                  fontSize: 28,
                  fontWeight: FontWeight.w700,
                  letterSpacing: -1,
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  quota == null
                      ? '登录后查看云端容量'
                      : '总容量 ${formatStorageBytes(quota.quota)}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: t.mono.copyWith(color: subFg, letterSpacing: 0),
                ),
              ),
            ],
          ),
          const SizedBox(height: 10),
          ClipRRect(
            borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
            child: LinearProgressIndicator(
              value: ratio,
              minHeight: 5,
              color: t.accent,
              backgroundColor: fg.withValues(alpha: .18),
            ),
          ),
          if (quota != null) ...[
            const SizedBox(height: MoyueSpace.sm),
            Text(
              '剩余 ${formatStorageBytes(quota.remaining)}',
              style: t.mono.copyWith(color: fg, letterSpacing: 0),
            ),
          ],
          const SizedBox(height: MoyueSpace.md),
          Wrap(
            spacing: 10,
            runSpacing: MoyueSpace.sm,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              FilledButton.icon(
                key: const Key('mobile-sync-now'),
                style: !t.editorial
                    ? FilledButton.styleFrom(
                        backgroundColor: t.accent,
                        foregroundColor: t.console,
                      )
                    : null,
                onPressed: canSync && !state.syncing ? state.syncNow : null,
                icon: const Icon(Icons.sync_rounded, size: 16),
                label: Text(state.syncing ? '同步中' : '立即同步'),
              ),
              TextButton(
                style: TextButton.styleFrom(foregroundColor: fg),
                onPressed: !canSync || state.busy ? null : state.refreshQuota,
                child: const Text('刷新用量'),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _topologyCard(MoyueThemeTokens t) {
    return MobileSurfaceCard(
      key: const Key('mobile-sync-topology'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Text(
                '多端账号同步',
                style: TextStyle(
                  color: t.ink,
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          SizedBox(
            height: 156,
            child: LayoutBuilder(
              builder: (context, box) => Stack(
                children: [
                  Positioned.fill(
                    child: CustomPaint(
                      painter: _TopologyLinesPainter(
                        rule: t.rule,
                        accent: t.accent,
                      ),
                    ),
                  ),
                  Align(
                    alignment: const Alignment(0, -0.82),
                    child: _hubBadge(t),
                  ),
                  Align(
                    alignment: Alignment.bottomCenter,
                    child: Row(
                      children: [
                        Expanded(
                          child: _deviceNode(
                            t: t,
                            icon: Icons.tablet_android_rounded,
                            name: 'Kindle',
                            status: '墨水屏',
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: _deviceNode(
                            t: t,
                            icon: Icons.laptop_mac_rounded,
                            name: '桌面端',
                            status: '电脑',
                          ),
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: _deviceNode(
                            t: t,
                            icon: Icons.phone_iphone_rounded,
                            name: '移动端',
                            status: '手机',
                            current: true,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _hubBadge(MoyueThemeTokens t) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
    decoration: BoxDecoration(
      color: t.editorial ? t.accent : t.console,
      borderRadius: BorderRadius.circular(t.editorial ? 999 : 0),
      border: Border.all(color: t.editorial ? t.accent : t.console),
    ),
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(
          Icons.hub_outlined,
          size: 14,
          color: t.editorial ? Colors.white : t.accent,
        ),
        const SizedBox(width: 6),
        Text(
          'MOYUE CLOUD',
          style: t.mono.copyWith(
            color: t.editorial ? Colors.white : t.onConsole,
            fontSize: 10,
          ),
        ),
      ],
    ),
  );

  Widget _deviceNode({
    required MoyueThemeTokens t,
    required IconData icon,
    required String name,
    required String status,
    bool current = false,
  }) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 8),
    decoration: BoxDecoration(
      color: current
          ? t.accent.withValues(alpha: t.editorial ? 0.12 : 0.14)
          : t.paper,
      borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
      border: Border.all(color: current ? t.accent : t.rule),
    ),
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 18, color: current ? t.accent : t.ink),
        const SizedBox(height: 4),
        Text(
          name,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            color: t.ink,
            fontSize: 12,
            fontWeight: FontWeight.w700,
          ),
        ),
        const SizedBox(height: 2),
        Text(status, style: TextStyle(color: t.muted, fontSize: 10)),
      ],
    ),
  );
}

class _TopologyLinesPainter extends CustomPainter {
  const _TopologyLinesPainter({required this.rule, required this.accent});

  final Color rule;
  final Color accent;

  @override
  void paint(Canvas canvas, Size size) {
    final hub = Offset(size.width / 2, 34);
    final targets = [
      Offset(size.width * 0.16, size.height - 62),
      Offset(size.width * 0.50, size.height - 62),
      Offset(size.width * 0.84, size.height - 62),
    ];
    for (var i = 0; i < targets.length; i++) {
      final paint = Paint()
        ..color = i == 2 ? accent : rule
        ..strokeWidth = i == 2 ? 1.8 : 1.2
        ..style = PaintingStyle.stroke;
      final midY = (hub.dy + targets[i].dy) / 2;
      final path = Path()
        ..moveTo(hub.dx, hub.dy)
        ..lineTo(hub.dx, midY)
        ..lineTo(targets[i].dx, midY)
        ..lineTo(targets[i].dx, targets[i].dy);
      canvas.drawPath(path, paint);
    }
  }

  @override
  bool shouldRepaint(covariant _TopologyLinesPainter old) =>
      old.rule != rule || old.accent != accent;
}
