import 'package:flutter/foundation.dart'
    show TargetPlatform, defaultTargetPlatform;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/memory_sdk.dart' show extractPairCode, normalizePairCode;
import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

/// M03/D05. Accepts the eight-character code shown on a Kindle and confirms it
/// with the signed-in 墨阅云 account.
class KindlePairPanel extends StatefulWidget {
  const KindlePairPanel({super.key, required this.state});

  final AppState state;

  @override
  State<KindlePairPanel> createState() => _KindlePairPanelState();
}

class _KindlePairPanelState extends State<KindlePairPanel> {
  static const _scanner = MethodChannel('moyue/qr_scanner');

  final _controller = TextEditingController();
  final _focus = FocusNode(debugLabel: 'Kindle pair code');
  bool _submitting = false;

  /// QR scanning needs the Android MethodChannel implementation.
  bool get _canScan => defaultTargetPlatform == TargetPlatform.android;

  AppState get state => widget.state;

  @override
  void dispose() {
    _controller.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_submitting) return;
    setState(() => _submitting = true);
    try {
      await state.confirmPair(_controller.text);
      if (state.pairSucceeded) _controller.clear();
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  Future<void> _scan() async {
    if (_submitting) return;
    setState(() => _submitting = true);
    try {
      final payload = await _scanner.invokeMethod<String>('scan');
      final code = extractPairCode(payload ?? '');
      if (code == null) {
        state.reportPairError('二维码中没有 8 位配对码，请对准 Kindle 上的配对码重试');
        return;
      }
      _controller.text = code;
      _controller.selection = TextSelection.collapsed(offset: code.length);
      await state.confirmDevicePairing(code);
      if (state.pairSucceeded) _controller.clear();
    } on PlatformException catch (exception) {
      state.reportPairError(
        exception.code == 'SCANNER_UNAVAILABLE'
            ? '当前系统没有可用的扫码器，请手动输入 Kindle 上的 8 位配对码'
            : exception.code == 'SCAN_CANCELLED'
            ? '已取消扫码，可手动输入 Kindle 上的 8 位配对码'
            : exception.message ?? '扫码失败，请手动输入 8 位配对码',
      );
    } on MissingPluginException {
      state.reportPairError('当前设备不支持扫码，请手动输入 Kindle 上的 8 位配对码');
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  Future<void> _renewDemoCode() async {
    if (_submitting) return;
    setState(() => _submitting = true);
    try {
      await state.renewDemoPair();
      if (state.demoPairCode case final String code) {
        _controller.text = code;
        _controller.selection = TextSelection.collapsed(offset: code.length);
      }
    } finally {
      if (mounted) setState(() => _submitting = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.moyue;
    final busy = _submitting || state.cloudBusy;
    final message = state.pairMessage;
    final success = state.pairSucceeded && !state.pairMessageIsError;
    final failed = state.pairMessageIsError;
    final color = success
        ? t.success
        : failed
        ? t.danger
        : t.muted;
    return Column(
      key: const Key('pair-panel'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Icon(Icons.keyboard_alt_outlined, size: 18, color: t.accent),
            const SizedBox(width: 8),
            Expanded(
              child: Text(
                'Kindle 配对码',
                style: TextStyle(
                  color: t.ink,
                  fontSize: 15,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
            if (state.isDemo)
              Text(
                '演示模式',
                style: t.mono.copyWith(color: t.muted, letterSpacing: 0),
              ),
          ],
        ),
        const SizedBox(height: MoyueSpace.sm),
        Text(
          '在 Kindle 打开「墨阅 → 设置 → 设备配对」：可输入它显示的 8 位配对码，'
          '或粘贴 moyue://pair?code=… / https://me.chen-cn.top/pair?code=… 配对链接。',
          style: t.caption.copyWith(height: 1.5),
        ),
        const SizedBox(height: 12),
        TextField(
          key: const Key('pair-code-input'),
          controller: _controller,
          focusNode: _focus,
          enabled: !busy,
          textCapitalization: TextCapitalization.characters,
          autofocus: false,
          onSubmitted: (_) => _submit(),
          inputFormatters: [
            FilteringTextInputFormatter.deny(RegExp(r'[\r\n\t]')),
            LengthLimitingTextInputFormatter(160),
          ],
          style: t.mono.copyWith(color: t.ink, letterSpacing: 2),
          decoration: InputDecoration(
            isDense: true,
            hintText: '例如 7K3M-9Q2X',
            prefixIcon: const Icon(Icons.pin_outlined, size: 18),
            suffixIcon: IconButton(
              key: const Key('pair-code-clear'),
              tooltip: '清空配对码',
              onPressed: busy || _controller.text.isEmpty
                  ? null
                  : () {
                      _controller.clear();
                      _focus.requestFocus();
                      setState(() {});
                    },
              icon: const Icon(Icons.close, size: 17),
            ),
          ),
          onChanged: (_) => setState(() {}),
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: MoyueSpace.sm,
          runSpacing: MoyueSpace.sm,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            FilledButton.icon(
              key: const Key('pair-confirm'),
              onPressed: busy ? null : _submit,
              icon: busy
                  ? const SizedBox(
                      width: 14,
                      height: 14,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.link_rounded, size: 17),
              label: Text(busy ? '正在配对' : '确认配对'),
            ),
            if (_canScan)
              FilledButton.tonalIcon(
                key: const Key('pair-scan-qr'),
                style: FilledButton.styleFrom(
                  backgroundColor: t.accent.withValues(alpha: .14),
                  foregroundColor: t.accent,
                ),
                onPressed: busy ? null : _scan,
                icon: const Icon(Icons.qr_code_scanner_rounded, size: 17),
                label: const Text('扫码配对 Kindle'),
              ),
            if (state.isDemo)
              TextButton(
                key: const Key('pair-demo-code'),
                onPressed: busy ? null : _renewDemoCode,
                child: const Text('生成演示码'),
              ),
          ],
        ),
        if (state.isDemo && state.demoPairCode != null) ...[
          const SizedBox(height: 6),
          SelectableText(
            '演示配对码：${_spaced(state.demoPairCode!)}',
            key: const Key('pair-demo-hint'),
            style: t.mono.copyWith(color: t.accent, letterSpacing: 1.5),
          ),
        ],
        if (message != null) ...[
          const SizedBox(height: 10),
          Container(
            key: const Key('pair-feedback'),
            padding: const EdgeInsets.symmetric(
              horizontal: 12,
              vertical: MoyueSpace.sm,
            ),
            decoration: BoxDecoration(
              color: color.withValues(alpha: .1),
              border: Border.all(color: color.withValues(alpha: .4)),
              borderRadius: BorderRadius.circular(t.controlRadius),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(
                  success
                      ? Icons.check_circle_outline
                      : failed
                      ? Icons.error_outline
                      : Icons.info_outline,
                  size: 16,
                  color: color,
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    message,
                    style: TextStyle(color: color, fontSize: 12, height: 1.45),
                  ),
                ),
              ],
            ),
          ),
        ],
      ],
    );
  }

  String _spaced(String code) {
    final clean = normalizePairCode(code);
    if (clean.length != 8) return code;
    return '${clean.substring(0, 4)} ${clean.substring(4)}';
  }
}
