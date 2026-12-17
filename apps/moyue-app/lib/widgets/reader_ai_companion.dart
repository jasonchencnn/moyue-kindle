import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../core/ai_companion.dart';
import '../state/app_state.dart';

/// Opens the mobile companion without losing the reading position or selection.
Future<void> showReaderAiCompanion(
  BuildContext context,
  AppState state, {
  AiContext? source,
}) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (sheetContext) {
    final media = MediaQuery.of(sheetContext);
    return Padding(
      padding: EdgeInsets.only(bottom: media.viewInsets.bottom),
      child: SizedBox(
        height: (media.size.height - media.viewInsets.bottom) * .76,
        child: SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(18, 4, 18, 8),
            child: Column(
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'AI 伴读',
                        style: Theme.of(sheetContext).textTheme.titleLarge,
                      ),
                    ),
                    IconButton(
                      tooltip: '关闭伴读',
                      onPressed: () => Navigator.pop(sheetContext),
                      icon: const Icon(Icons.close),
                    ),
                  ],
                ),
                Expanded(
                  child: ReaderAiCompanion(
                    state: state,
                    source: source,
                    onJump: (book, citation) {
                      Navigator.pop(sheetContext);
                      unawaited(state.jumpToCompanionCitation(book, citation));
                    },
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  },
);

/// Companion actions, privacy controls, and verified in-book citations.
class ReaderAiCompanion extends StatefulWidget {
  const ReaderAiCompanion({
    super.key,
    required this.state,
    this.source,
    this.onJump,
  });

  final AppState state;
  final AiContext? source;
  final void Function(String, AiCitation)? onJump;

  @override
  State<ReaderAiCompanion> createState() => _ReaderAiCompanionState();
}

class _ReaderAiCompanionState extends State<ReaderAiCompanion> {
  final _question = TextEditingController();
  String? _feedback;
  bool _canAsk = false;

  AiCompanion get _companion => widget.state.aiCompanion;

  Future<void> _settings(Future<void> Function() update) async {
    setState(() => _feedback = null);
    try {
      await update();
    } catch (_) {
      if (mounted) setState(() => _feedback = '无法写入本地配置，本次会话内生效。');
    }
  }

  void _clearHistory() {
    _question.clear();
    _companion.clearHistory();
    setState(() {
      _canAsk = false;
      _feedback = '已清空本地对话';
    });
  }

  void _revoke() {
    _question.clear();
    setState(() => _canAsk = false);
    unawaited(_settings(() => _companion.setAuthorized(false)));
  }

  Future<void> _configure() async {
    final config = await showDialog<AiConfig>(
      context: context,
      builder: (_) => _AiConfigDialog(config: _companion.config),
    );
    if (!mounted || config == null) return;
    await _settings(() => _companion.saveConfig(config));
  }

  Future<void> _ask(AiAction action, String book) async {
    final state = widget.state;
    final source = widget.source ?? state.companionContext();
    if (source == null || source.book != book) return;
    if (source.page.excerpt.trim().isEmpty && source.selection == null) {
      setState(() => _feedback = '本页没有可供伴读的正文。');
      return;
    }
    final question = _question.text;
    setState(() => _feedback = null);
    final answer = await _companion.ask(
      action,
      source,
      question: question,
      search: (query, isCurrent) =>
          state.searchReader(query, isCurrent: isCurrent),
    );
    if (mounted &&
        answer != null &&
        action == AiAction.question &&
        _question.text == question) {
      _question.clear();
      setState(() => _canAsk = false);
    }
  }

  @override
  void dispose() {
    _question.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => DefaultTextStyle.merge(
    style: TextStyle(color: Theme.of(context).colorScheme.onSurface),
    child: ListenableBuilder(
      listenable: _companion,
      builder: (context, _) {
        final book = widget.state.activeBook?.hash;
        if (book == null ||
            (widget.source != null && widget.source!.book != book)) {
          return const SizedBox.shrink();
        }
        final busy = _companion.busyFor(book);
        final answers = _companion.historyFor(book);
        final theme = Theme.of(context);
        final foreground = theme.colorScheme.onSurface;
        final title = theme.textTheme.titleSmall?.copyWith(color: foreground);
        final detail = theme.textTheme.bodySmall?.copyWith(color: foreground);
        if (!_companion.authorized) {
          return ListView(
            key: const Key('ai-companion-panel'),
            children: [
              Text(
                '启用 AI 伴读',
                style: theme.textTheme.titleMedium?.copyWith(color: foreground),
              ),
              const SizedBox(height: 8),
              const Text(
                '使用自设接口时，仅在你主动提问或选择快捷动作后发送所选段落或本页摘录，'
                '以及问题和模型参数。书内关联检索在设备上完成。'
                '接口配置与密钥保存在本设备，对话保留到应用退出。可随时撤回授权或清空对话。',
              ),
              const SizedBox(height: 12),
              Align(
                alignment: Alignment.centerLeft,
                child: FilledButton(
                  key: const Key('ai-authorize'),
                  onPressed: () =>
                      _settings(() => _companion.setAuthorized(true)),
                  child: const Text('开启伴读'),
                ),
              ),
              if (_companion.hasHistory)
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton(
                    key: const Key('ai-clear-history'),
                    onPressed: _clearHistory,
                    child: const Text('清空本地对话'),
                  ),
                ),
              if (!_companion.config.isEmpty)
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton(
                    key: const Key('ai-clear-config'),
                    onPressed: () => _settings(_companion.clearConfig),
                    child: const Text('清除接口与密钥'),
                  ),
                ),
              if (_feedback case final feedback?) Text(feedback),
            ],
          );
        }
        return ListView(
          key: const Key('ai-companion-panel'),
          children: [
            Text(
              _companion.config.endpoint == null ? '离线本地伴读模式' : '自设接口 · 按需发送摘录',
              style: title,
            ),
            if (widget.source?.selection case final selection?)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  selection.excerpt,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            Wrap(
              children: [
                TextButton(
                  key: const Key('ai-configure'),
                  onPressed: _configure,
                  child: const Text('接口设置'),
                ),
                TextButton(
                  key: const Key('ai-revoke'),
                  onPressed: _revoke,
                  child: const Text('撤回授权'),
                ),
                TextButton(
                  key: const Key('ai-clear-history'),
                  onPressed: _clearHistory,
                  child: const Text('清空本地对话'),
                ),
                if (!_companion.config.isEmpty)
                  TextButton(
                    key: const Key('ai-clear-config'),
                    onPressed: () => _settings(_companion.clearConfig),
                    child: const Text('清除接口与密钥'),
                  ),
              ],
            ),
            Wrap(
              spacing: 6,
              runSpacing: 4,
              children: [
                for (final action in AiAction.values.where(
                  (item) => item != AiAction.question,
                ))
                  OutlinedButton(
                    key: ValueKey('ai-action-${action.name}'),
                    style: OutlinedButton.styleFrom(
                      foregroundColor: foreground,
                      disabledForegroundColor: foreground.withValues(
                        alpha: .45,
                      ),
                    ),
                    onPressed:
                        busy ||
                            (action == AiAction.explain &&
                                widget.source?.selection == null)
                        ? null
                        : () => _ask(action, book),
                    child: Text(action.label),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    key: const Key('ai-question'),
                    controller: _question,
                    style: TextStyle(color: foreground),
                    decoration: InputDecoration(
                      hintText: '问问这段内容',
                      hintStyle: TextStyle(
                        color: foreground.withValues(alpha: .7),
                      ),
                    ),
                    onChanged: (value) =>
                        setState(() => _canAsk = value.trim().isNotEmpty),
                    onSubmitted: (_) {
                      if (_canAsk && !busy) {
                        unawaited(_ask(AiAction.question, book));
                      }
                    },
                  ),
                ),
                IconButton(
                  key: const Key('ai-send'),
                  tooltip: '发送问题',
                  onPressed: busy || !_canAsk
                      ? null
                      : () => _ask(AiAction.question, book),
                  icon: const Icon(Icons.send_outlined),
                ),
              ],
            ),
            if (busy)
              const Padding(
                padding: EdgeInsets.symmetric(vertical: 8),
                child: Text('正在查找或生成回答…'),
              ),
            if (_feedback case final feedback?)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(feedback),
              ),
            for (final (index, answer) in answers.reversed.indexed) ...[
              const Divider(height: 24),
              Text(answer.prompt, style: title),
              Text(
                answer.offline
                    ? (answer.requestFailed ? '接口暂不可用 · 离线本地伴读模式' : '离线本地伴读模式')
                    : '自设接口回答',
                style: detail,
              ),
              const SizedBox(height: 6),
              SelectableText(answer.text, style: TextStyle(color: foreground)),
              for (final (quoteIndex, citation) in answer.citations.indexed)
                Card(
                  color: foreground.withValues(alpha: .08),
                  elevation: 0,
                  child: ListTile(
                    key: ValueKey('ai-citation-$index-$quoteIndex'),
                    dense: true,
                    textColor: foreground,
                    iconColor: foreground,
                    title: Text('第 ${citation.page + 1} 页'),
                    subtitle: Text(
                      citation.excerpt,
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                    ),
                    trailing: const Icon(Icons.arrow_outward, size: 16),
                    onTap: () {
                      final jump = widget.onJump;
                      if (jump != null) {
                        jump(book, citation);
                      } else {
                        unawaited(
                          widget.state.jumpToCompanionCitation(book, citation),
                        );
                      }
                    },
                  ),
                ),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  key: ValueKey('ai-save-note-$index'),
                  onPressed: () async {
                    final saved = await widget.state.saveCompanionAnswer(
                      book,
                      answer,
                    );
                    if (mounted) {
                      setState(
                        () => _feedback = saved ? '已保存为本书批注' : '无法保存这条批注',
                      );
                    }
                  },
                  icon: const Icon(Icons.edit_note, size: 18),
                  label: const Text('保存为批注'),
                ),
              ),
            ],
          ],
        );
      },
    ),
  );
}

class _AiConfigDialog extends StatefulWidget {
  const _AiConfigDialog({required this.config});
  final AiConfig config;

  @override
  State<_AiConfigDialog> createState() => _AiConfigDialogState();
}

class _AiConfigDialogState extends State<_AiConfigDialog> {
  late final _url = TextEditingController(text: widget.config.baseUrl);
  late final _key = TextEditingController(text: widget.config.apiKey);
  late final _model = TextEditingController(text: widget.config.model);
  String? _error;

  @override
  void dispose() {
    _url.dispose();
    _key.dispose();
    _model.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('伴读接口设置'),
    scrollable: true,
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text(
          '填写兼容 OpenAI Chat Completions 的接口。远程接口须使用 HTTPS，'
          '本地回环地址（localhost、127.0.0.1、[::1]）可使用 HTTP。'
          '密钥以明文存于本设备的应用配置。',
        ),
        TextField(
          key: const Key('ai-base-url'),
          controller: _url,
          keyboardType: TextInputType.url,
          autocorrect: false,
          decoration: const InputDecoration(labelText: 'API 基础地址（含版本路径）'),
        ),
        TextField(
          key: const Key('ai-api-key'),
          controller: _key,
          obscureText: true,
          enableSuggestions: false,
          autocorrect: false,
          decoration: const InputDecoration(labelText: 'API 密钥（按接口要求）'),
        ),
        TextField(
          key: const Key('ai-model'),
          controller: _model,
          autocorrect: false,
          decoration: const InputDecoration(labelText: '模型'),
        ),
        if (_error case final error?) Text(error),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('取消'),
      ),
      FilledButton(
        key: const Key('ai-config-save'),
        onPressed: () {
          final config = AiConfig(
            baseUrl: _url.text.trim(),
            model: _model.text.trim(),
            apiKey: _key.text.trim(),
          );
          if (config.endpoint == null) {
            setState(() => _error = '请填写模型名称，并使用 HTTPS 地址或本地回环 HTTP 地址。');
            return;
          }
          Navigator.pop(context, config);
        },
        child: const Text('保存'),
      ),
    ],
  );
}
