import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import '../state/app_state.dart';
import '../theme/moyue_theme.dart';

/// Shared login, registration, and account feedback for both app shells.
class AccountForm extends StatefulWidget {
  const AccountForm({super.key, required this.state});

  final AppState state;

  @override
  State<AccountForm> createState() => _AccountFormState();
}

enum _AuthMode { login, register }

class _AccountFormState extends State<AccountForm> {
  final _email = TextEditingController();
  final _password = TextEditingController();
  final _confirmPassword = TextEditingController();
  var _mode = _AuthMode.login;
  String? _localError;

  @override
  void dispose() {
    _email.dispose();
    _password.dispose();
    _confirmPassword.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final state = widget.state;
    if (state.busy) return;
    final email = _email.text;
    final password = _password.text;
    if (_localError != null) {
      setState(() => _localError = null);
    }
    if (_mode == _AuthMode.register) {
      if (email.trim().isEmpty || password.trim().isEmpty) {
        state.clearAuthMessage();
        setState(() => _localError = '请输入邮箱和密码');
        return;
      }
      if (utf8.encode(password).length < 6) {
        state.clearAuthMessage();
        setState(() => _localError = '密码至少需要 6 位字符');
        return;
      }
      if (_confirmPassword.text.isNotEmpty && _confirmPassword.text != password) {
        state.clearAuthMessage();
        setState(() => _localError = '两次输入的密码不一致');
        return;
      }
    }
    await switch (_mode) {
      _AuthMode.login => state.login(email, password),
      _AuthMode.register => state.register(email, password),
    };
    if (mounted && state.authMessage != null && !state.authMessageIsError) {
      _password.clear();
      _confirmPassword.clear();
    }
  }

  @override
  Widget build(BuildContext context) {
    final state = widget.state;
    final registering = _mode == _AuthMode.register;
    final feedbackMessage = _localError ?? state.authMessage;
    final feedbackIsError = _localError != null || state.authMessageIsError;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (state.session != null)
          Align(
            alignment: Alignment.centerLeft,
            child: OutlinedButton.icon(
              key: const Key('auth-logout'),
              onPressed: state.busy
                  ? null
                  : () async {
                      await state.logout();
                      if (mounted && state.session == null) {
                        setState(() {
                          _mode = _AuthMode.login;
                          _localError = null;
                          _confirmPassword.clear();
                        });
                      }
                    },
              icon: const Icon(Icons.logout_rounded, size: 16),
              label: const Text('退出登录'),
            ),
          )
        else ...[
          SegmentedButton<_AuthMode>(
            key: const Key('auth-mode'),
            segments: const [
              ButtonSegment(value: _AuthMode.login, label: Text('登录')),
              ButtonSegment(value: _AuthMode.register, label: Text('注册')),
            ],
            selected: {_mode},
            onSelectionChanged: state.busy
                ? null
                : (selection) {
                    setState(() {
                      _mode = selection.single;
                      _localError = null;
                    });
                    state.clearAuthMessage();
                  },
          ),
          const SizedBox(height: 16),
          TextField(
            key: const Key('auth-email'),
            controller: _email,
            enabled: !state.busy,
            keyboardType: TextInputType.emailAddress,
            textInputAction: TextInputAction.next,
            onChanged: (_) {
              if (_localError != null) setState(() => _localError = null);
            },
            decoration: const InputDecoration(labelText: '邮箱'),
          ),
          const SizedBox(height: 12),
          TextField(
            key: const Key('auth-password'),
            controller: _password,
            enabled: !state.busy,
            obscureText: true,
            textInputAction: registering
                ? TextInputAction.next
                : TextInputAction.done,
            onChanged: (_) {
              if (_localError != null) setState(() => _localError = null);
            },
            onSubmitted: registering ? null : (_) => _submit(),
            decoration: InputDecoration(
              labelText: '密码',
              helperText: registering ? '密码至少 6 位字符' : null,
            ),
          ),
          if (registering) ...[
            const SizedBox(height: 12),
            TextField(
              key: const Key('auth-confirm-password'),
              controller: _confirmPassword,
              enabled: !state.busy,
              obscureText: true,
              textInputAction: TextInputAction.done,
              onChanged: (_) {
                if (_localError != null) setState(() => _localError = null);
              },
              onSubmitted: (_) => _submit(),
              decoration: const InputDecoration(
                labelText: '确认密码',
                hintText: '请再次输入密码',
              ),
            ),
          ],
          const SizedBox(height: 16),
          FilledButton(
            key: const Key('auth-submit'),
            onPressed: state.busy ? null : _submit,
            child: Text(registering ? '注册账号' : '邮箱登录'),
          ),
        ],
        if (feedbackMessage case final String message)
          Padding(
            padding: const EdgeInsets.only(top: 12),
            child: _AuthFeedback(
              message: message,
              isError: feedbackIsError,
            ),
          ),
      ],
    );
  }
}

class _AuthFeedback extends StatelessWidget {
  const _AuthFeedback({required this.message, required this.isError});

  final String message;
  final bool isError;

  @override
  Widget build(BuildContext context) {
    final foreground = isError
        ? const Color(0xff991b1b)
        : const Color(0xff166534);
    return Semantics(
      liveRegion: true,
      child: Container(
        key: const Key('auth-feedback'),
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: isError ? const Color(0xfffee2e2) : const Color(0xffdcfce7),
          borderRadius: BorderRadius.circular(context.moyue.editorial ? 12 : 0),
        ),
        child: Row(
          children: [
            Icon(
              isError ? Icons.error_outline : Icons.check_circle_outline,
              color: foreground,
              size: 20,
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text(message, style: TextStyle(color: foreground)),
            ),
          ],
        ),
      ),
    );
  }
}
