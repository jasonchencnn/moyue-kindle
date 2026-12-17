import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/zlibrary.dart';
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

/// D07/M07. The device-side Z-Library shelf: the cloud publishes entries, the
/// device signs in, searches and downloads directly from the chosen mirror.
class ZLibraryView extends StatefulWidget {
  const ZLibraryView({
    super.key,
    required this.state,
    this.compact = false,
    this.autoLoad = true,
  });

  final AppState state;
  final bool compact;
  final bool autoLoad;

  @override
  State<ZLibraryView> createState() => _ZLibraryViewState();
}

class _ZLibraryViewState extends State<ZLibraryView> {
  final _custom = TextEditingController();
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _search = TextEditingController();

  AppState get state => widget.state;

  @override
  void initState() {
    super.initState();
    if (widget.autoLoad && !state.zlibraryEntriesFromCloud) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        unawaited(state.loadZLibraryEntries());
      });
    }
  }

  @override
  void dispose() {
    _custom.dispose();
    _email.dispose();
    _password.dispose();
    _search.dispose();
    super.dispose();
  }

  Future<void> _applyCustom() async {
    if (state.useCustomZLibraryEntry(_custom.text) && mounted) {
      _custom.clear();
    }
  }

  Future<void> _login() async {
    final ok = await state.zlibraryLogin(_email.text, _password.text);
    if (ok) _password.clear();
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final entry = state.zlibraryEntry;
    return LayoutBuilder(
      builder: (context, constraints) {
        final compact = widget.compact || constraints.maxWidth < 960;
        return Column(
          key: const Key('zlibrary-view'),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _header(t, compact),
            const SizedBox(height: 14),
            _statusBanner(t),
            const SizedBox(height: 14),
            if (compact)
              Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _entriesCard(t),
                  const SizedBox(height: 14),
                  _accountCard(t),
                  const SizedBox(height: 14),
                  _searchCard(t, entry),
                ],
              )
            else
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(flex: 4, child: _entriesCard(t)),
                  const SizedBox(width: 20),
                  Expanded(
                    flex: 6,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        _accountCard(t),
                        const SizedBox(height: 16),
                        _searchCard(t, entry),
                      ],
                    ),
                  ),
                ],
              ),
          ],
        );
      },
    );
  }

  Widget _header(MoyueThemeTokens t, bool compact) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              'Z-Library',
              style: TextStyle(
                color: t.ink,
                fontSize: compact ? 26 : 34,
                fontWeight: FontWeight.w900,
                letterSpacing: -1,
              ),
            ),
            const SizedBox(height: 4),
            Text(
              '墨阅云只发布可用入口；登录、搜索与下载由本设备直连完成，云端不代理任何流量。',
              style: TextStyle(color: t.muted, fontSize: 12, height: 1.5),
            ),
          ],
        ),
      ),
      const SizedBox(width: 10),
      IconButton(
        key: const Key('zlib-refresh'),
        tooltip: '刷新入口',
        onPressed: state.zlibraryBusy ? null : state.loadZLibraryEntries,
        icon: const Icon(Icons.refresh, size: 20),
      ),
    ],
  );

  Widget _statusBanner(MoyueThemeTokens t) {
    final message = state.zlibraryMessage;
    if (message == null) return const SizedBox.shrink();
    final color = state.zlibraryMessageIsError
        ? const Color(0xffb42318)
        : t.accent;
    return Container(
      key: const Key('zlib-status'),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
      decoration: BoxDecoration(
        color: color.withValues(alpha: .1),
        border: Border.all(color: color.withValues(alpha: .4)),
        borderRadius: BorderRadius.circular(t.editorial ? 12 : 0),
      ),
      child: Row(
        children: [
          Icon(
            state.zlibraryMessageIsError
                ? Icons.error_outline
                : Icons.info_outline,
            size: 16,
            color: color,
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              message,
              style: TextStyle(color: color, fontSize: 12, height: 1.4),
            ),
          ),
        ],
      ),
    );
  }

  Widget _entriesCard(MoyueThemeTokens t) {
    final entries = state.zlibraryEntries;
    final selected = state.zlibraryEntry;
    return _card(
      t,
      key: const Key('zlib-entries-card'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.public, size: 18, color: t.accent),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  '可用入口',
                  style: TextStyle(
                    color: t.ink,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              Text(
                state.zlibraryEntriesFromCloud ? '云端监控' : '本地兜底',
                style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
              ),
            ],
          ),
          const SizedBox(height: 10),
          if (state.zlibraryBusy && entries.isEmpty)
            const Padding(
              padding: EdgeInsets.symmetric(vertical: 14),
              child: Center(
                child: SizedBox(
                  width: 18,
                  height: 18,
                  child: CircularProgressIndicator(strokeWidth: 2),
                ),
              ),
            ),
          for (final item in entries)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: InkWell(
                key: ValueKey('zlib-entry-${item.id}'),
                onTap: () => state.selectZLibraryEntry(item),
                borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
                child: Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10,
                    vertical: 9,
                  ),
                  decoration: BoxDecoration(
                    color: selected?.url == item.url
                        ? t.accent.withValues(alpha: .12)
                        : t.paper,
                    border: Border.all(
                      color: selected?.url == item.url ? t.accent : t.rule,
                    ),
                    borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
                  ),
                  child: Row(
                    children: [
                      Icon(
                        item.online
                            ? Icons.check_circle
                            : Icons.radio_button_unchecked,
                        size: 14,
                        color: item.online ? t.accent : t.muted,
                      ),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              item.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: t.ink,
                                fontSize: 13,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                            Text(
                              item.url,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: t.mono.copyWith(
                                color: t.muted,
                                letterSpacing: 0,
                                fontSize: 10,
                              ),
                            ),
                          ],
                        ),
                      ),
                      if (item.latencyMs case final int latency)
                        Text(
                          '${latency}ms',
                          style: t.mono.copyWith(
                            color: t.muted,
                            letterSpacing: 0,
                            fontSize: 10,
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          const SizedBox(height: 4),
          TextField(
            key: const Key('zlib-custom-url'),
            controller: _custom,
            enabled: !state.zlibraryBusy,
            keyboardType: TextInputType.url,
            onSubmitted: (_) => _applyCustom(),
            style: t.mono.copyWith(color: t.ink),
            decoration: const InputDecoration(
              isDense: true,
              hintText: '自定义入口 https://your-mirror.example',
              prefixIcon: Icon(Icons.link, size: 17),
            ),
          ),
          const SizedBox(height: 8),
          OutlinedButton.icon(
            key: const Key('zlib-custom-apply'),
            onPressed: state.zlibraryBusy ? null : _applyCustom,
            icon: const Icon(Icons.add_link, size: 16),
            label: const Text('使用自定义入口'),
          ),
        ],
      ),
    );
  }

  Widget _accountCard(MoyueThemeTokens t) {
    final session = state.zlibrarySession;
    final entry = state.zlibraryEntry;
    return _card(
      t,
      key: const Key('zlib-account-card'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.key_outlined, size: 18, color: t.accent),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  session == null ? '端侧登录' : '已登录 ${session.email ?? ''}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: t.ink,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              if (entry != null)
                Flexible(
                  child: Text(
                    entry.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
                  ),
                ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            session == null
                ? '账号密码只发送给所选的 Z-Library 入口，墨阅云不会收到。'
                : '登录凭据保存在本次会话内，退出应用即清除。',
            style: TextStyle(color: t.muted, fontSize: 11, height: 1.45),
          ),
          if (session == null) ...[
            const SizedBox(height: 12),
            TextField(
              key: const Key('zlib-email'),
              controller: _email,
              enabled: !state.zlibraryBusy,
              keyboardType: TextInputType.emailAddress,
              autofillHints: const [AutofillHints.email],
              style: t.mono.copyWith(color: t.ink),
              decoration: const InputDecoration(
                isDense: true,
                hintText: 'Z-Library 邮箱',
                prefixIcon: Icon(Icons.alternate_email, size: 17),
              ),
            ),
            const SizedBox(height: 8),
            TextField(
              key: const Key('zlib-password'),
              controller: _password,
              enabled: !state.zlibraryBusy,
              obscureText: true,
              autofillHints: const [AutofillHints.password],
              onSubmitted: (_) => _login(),
              style: t.mono.copyWith(color: t.ink),
              decoration: const InputDecoration(
                isDense: true,
                hintText: '密码',
                prefixIcon: Icon(Icons.password, size: 17),
              ),
            ),
            const SizedBox(height: 10),
            FilledButton.icon(
              key: const Key('zlib-login'),
              onPressed: state.zlibraryBusy ? null : _login,
              icon: state.zlibraryBusy
                  ? const SizedBox(
                      width: 14,
                      height: 14,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.login, size: 16),
              label: const Text('登录所选入口'),
            ),
          ] else
            Align(
              alignment: Alignment.centerRight,
              child: TextButton(
                key: const Key('zlib-logout'),
                onPressed: state.logoutZLibrary,
                child: const Text('切换账号'),
              ),
            ),
        ],
      ),
    );
  }

  Widget _searchCard(MoyueThemeTokens t, ZLibraryEntry? entry) {
    final canSearch = state.zlibrarySession != null;
    return _card(
      t,
      key: const Key('zlib-search-card'),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.search, size: 18, color: t.accent),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  '按书名搜索',
                  style: TextStyle(
                    color: t.ink,
                    fontSize: 15,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
              if (state.zlibraryResults.isNotEmpty)
                Text(
                  '${state.zlibraryResults.length} 条',
                  style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
                ),
            ],
          ),
          const SizedBox(height: 10),
          Row(
            children: [
              Expanded(
                child: TextField(
                  key: const Key('zlib-search'),
                  controller: _search,
                  enabled: canSearch && !state.zlibraryBusy,
                  onSubmitted: (value) =>
                      unawaited(state.zlibrarySearch(value)),
                  style: t.mono.copyWith(color: t.ink),
                  decoration: InputDecoration(
                    isDense: true,
                    hintText: canSearch ? '输入书名、作者或 ISBN' : '先登录再搜索',
                    prefixIcon: const Icon(Icons.menu_book_outlined, size: 17),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              FilledButton(
                key: const Key('zlib-search-submit'),
                onPressed: canSearch && !state.zlibraryBusy
                    ? () => unawaited(state.zlibrarySearch(_search.text))
                    : null,
                child: const Text('搜索'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (!canSearch)
            Text(
              '尚未登录。选择一个入口并登录后，结果会直接出现在这里。',
              style: TextStyle(color: t.muted, fontSize: 12),
            )
          else if (state.zlibraryResults.isEmpty)
            Text(
              entry == null ? '请选择一个入口' : '入口 ${entry.name} 已就绪，搜索后可直接下载入库。',
              style: TextStyle(color: t.muted, fontSize: 12),
            )
          else
            Column(
              key: const Key('zlib-results'),
              children: [
                for (final book in state.zlibraryResults) _resultRow(t, book),
              ],
            ),
        ],
      ),
    );
  }

  Widget _resultRow(MoyueThemeTokens t, ZLibraryBook book) => Container(
    key: ValueKey('zlib-book-${book.id}'),
    margin: const EdgeInsets.only(bottom: 8),
    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
    decoration: BoxDecoration(
      color: t.paper,
      border: Border.all(color: t.rule),
      borderRadius: BorderRadius.circular(t.editorial ? 10 : 0),
    ),
    child: Row(
      children: [
        _resultCover(t, book),
        const SizedBox(width: 10),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                book.title,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: t.ink,
                  fontSize: 13,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 2),
              Text(
                [
                  if (book.author.isNotEmpty) book.author,
                  if (book.year.isNotEmpty) book.year,
                  book.displaySize,
                ].join(' · '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: t.muted, fontSize: 11),
              ),
            ],
          ),
        ),
        const SizedBox(width: 8),
        FilledButton.tonalIcon(
          key: ValueKey('zlib-download-${book.id}'),
          onPressed: state.zlibraryBusy
              ? null
              : () => unawaited(state.downloadZLibraryBook(book)),
          icon: const Icon(Icons.download, size: 15),
          label: const Text('下载入库'),
        ),
      ],
    ),
  );

  Widget _resultCover(MoyueThemeTokens t, ZLibraryBook book) {
    final url = book.coverUrl?.trim();
    final radius = BorderRadius.circular(t.editorial ? 6 : 2);
    return ClipRRect(
      borderRadius: radius,
      child: SizedBox(
        width: 40,
        height: 54,
        child: url != null && url.isNotEmpty
            ? Image.network(
                url,
                fit: BoxFit.cover,
                errorBuilder: (_, _, _) => _resultCoverFallback(t, book),
              )
            : _resultCoverFallback(t, book),
      ),
    );
  }

  Widget _resultCoverFallback(MoyueThemeTokens t, ZLibraryBook book) =>
      DecoratedBox(
        decoration: BoxDecoration(
          color: t.console.withValues(alpha: .08),
          border: Border.all(color: t.rule),
        ),
        child: Center(
          child: Text(
            book.extension.toUpperCase(),
            style: t.mono.copyWith(color: t.muted, fontSize: 9),
          ),
        ),
      );

  Widget _card(MoyueThemeTokens t, {required Key key, required Widget child}) =>
      Container(
        key: key,
        padding: const EdgeInsets.fromLTRB(14, 13, 14, 14),
        decoration: BoxDecoration(
          color: t.panel,
          border: Border.all(color: t.rule),
          borderRadius: BorderRadius.circular(t.editorial ? 16 : 0),
        ),
        child: child,
      );
}
