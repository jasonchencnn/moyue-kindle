import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';
import '../widgets/account_form.dart';

/// D05. Sign in or manage the current Moyue account.
class AccountPage extends StatelessWidget {
  const AccountPage({super.key, required this.state});

  final AppState state;

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final account = state.session;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(
        MoyueSpace.xl,
        MoyueSpace.lg,
        MoyueSpace.xl,
        MoyueSpace.xxl,
      ),
      child: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 512),
          child: Container(
            padding: const EdgeInsets.all(MoyueSpace.xl),
            decoration: BoxDecoration(
              color: t.editorial ? t.elevated : t.panel,
              border: Border.all(color: t.rule),
              borderRadius: BorderRadius.circular(t.editorial ? 20 : 0),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(child: Text('墨阅账号', style: t.pageTitle)),
                    if (account != null)
                      Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: 10,
                          vertical: 4,
                        ),
                        decoration: BoxDecoration(
                          color: t.accentSoft,
                          borderRadius: BorderRadius.circular(t.pillRadius),
                        ),
                        child: Text(
                          '已登录',
                          style: t.mono.copyWith(
                            color: t.accent,
                            letterSpacing: 0,
                          ),
                        ),
                      ),
                  ],
                ),
                const SizedBox(height: MoyueSpace.sm),
                Text(
                  state.isDemo
                      ? '本地演示账号'
                      : account != null
                      ? '已登录，正在同步书库、阅读进度和批注'
                      : '登录或注册墨阅账号，同步书库、阅读进度和批注',
                  style: t.caption.copyWith(fontSize: 13),
                ),
                if (account != null) ...[
                  const SizedBox(height: MoyueSpace.md),
                  Text(
                    account.email ?? account.userId,
                    style: t.cardTitle,
                  ),
                ],
                const SizedBox(height: MoyueSpace.lg),
                AccountForm(state: state),
                const SizedBox(height: MoyueSpace.lg),
                Container(
                  padding: const EdgeInsets.all(MoyueSpace.md),
                  decoration: BoxDecoration(
                    color: t.paper,
                    border: Border.all(color: t.rule),
                    borderRadius: BorderRadius.circular(t.controlRadius),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Row(
                        children: [
                          Icon(
                            Icons.keyboard_alt_outlined,
                            size: 18,
                            color: t.accent,
                          ),
                          const SizedBox(width: MoyueSpace.sm),
                          Text('配对 Kindle', style: t.cardTitle),
                        ],
                      ),
                      const SizedBox(height: MoyueSpace.sm),
                      Text(
                        '在墨阅云页输入 Kindle 上的 8 位配对码、粘贴配对链接，或直接扫码。',
                        style: t.caption,
                      ),
                      const SizedBox(height: 12),
                      Align(
                        alignment: Alignment.centerLeft,
                        child: OutlinedButton.icon(
                          key: const Key('account-pair-kindle'),
                          onPressed: () => state.navigate(AppSection.cloud),
                          icon: const Icon(
                            Icons.arrow_forward_rounded,
                            size: 16,
                          ),
                          label: const Text('前往配对'),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
