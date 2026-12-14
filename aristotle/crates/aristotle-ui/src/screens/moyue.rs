// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moyue Cloud labels used by the shelf, account, settings and reader.

/// Text in the current UI language. The shared locale files are outside this feature's crates.
pub fn text(zh: &'static str, en: &'static str) -> &'static str {
    if aristotle_i18n::locale().code == "zh" {
        zh
    } else {
        en
    }
}

/// The primary cloud library's name.
pub fn name() -> &'static str {
    text("墨阅云", "Moyue Cloud")
}

/// The deep link the pairing QR code carries, for the phone app to scan.
pub fn pair_uri(code: &str) -> String {
    format!("moyue://pair?code={code}")
}

/// The account login heading.
pub fn login() -> &'static str {
    text("登录墨阅云", "Sign in to Moyue Cloud")
}

/// The account registration heading.
pub fn register_title() -> &'static str {
    text("注册墨阅云", "Create Moyue Cloud account")
}

/// Mode tab label for signing in.
pub fn mode_login() -> &'static str {
    text("登录", "Sign in")
}

/// Mode tab label for creating a new account.
pub fn mode_register() -> &'static str {
    text("注册", "Register")
}

/// Confirm-password field label.
pub fn confirm_password() -> &'static str {
    text("确认密码", "Confirm password")
}

/// Confirm-password placeholder text.
pub fn confirm_password_placeholder() -> &'static str {
    text("请再次输入密码", "Re-enter your password")
}

/// Submit button label in registration mode.
pub fn register_submit() -> &'static str {
    text("注册并登录", "Register & sign in")
}

/// Loading label while registration is in flight.
pub fn registering() -> &'static str {
    text("正在注册…", "Creating account…")
}

/// The single-book upload label.
pub fn sync_book() -> &'static str {
    text("同步至墨阅云", "Sync to Moyue Cloud")
}

/// Format `(used_bytes, quota_bytes)` into a concise e-ink storage label.
pub fn format_quota(used_bytes: u64, quota_bytes: u64) -> String {
    fn human(bytes: u64) -> String {
        const MIB: f64 = 1024.0 * 1024.0;
        const KIB: f64 = 1024.0;
        if bytes >= 1024 * 1024 {
            let mb = bytes as f64 / MIB;
            if (mb - mb.round()).abs() < 0.05 {
                format!("{:.0} MiB", mb)
            } else {
                format!("{:.1} MiB", mb)
            }
        } else if bytes >= 1024 {
            format!("{:.0} KiB", bytes as f64 / KIB)
        } else {
            format!("{bytes} B")
        }
    }
    format!(
        "{} {} / {}",
        text("云空间", "Storage"),
        human(used_bytes),
        human(quota_bytes)
    )
}
