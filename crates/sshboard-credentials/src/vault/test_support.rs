//! テストの道具。**出てくる値は、どれも見て分かる偽物です。**

use super::{BiometricCheck, LoginDraft, MemoryBackend, UnlockAttempt, UnlockSettings, Vault};
use crate::OneTimeKey;

/// テストで使うマスターパスワード（偽物）。
pub(super) const MASTER: &str = "correct horse";
/// テストの「いま」（UNIX 秒）。
pub(super) const NOW: u64 = 1_000_000;

/// 言われたとおりに答える、偽の生体認証。
pub(super) struct FakeBiometric {
    pub passes: bool,
}

impl BiometricCheck for FakeBiometric {
    fn confirm(&self) -> Result<(), String> {
        if self.passes {
            Ok(())
        } else {
            Err("取り消されました".to_owned())
        }
    }
}

pub(super) const BIOMETRIC_OK: FakeBiometric = FakeBiometric { passes: true };
pub(super) const BIOMETRIC_NG: FakeBiometric = FakeBiometric { passes: false };

pub(super) fn draft(title: &str) -> LoginDraft {
    LoginDraft {
        title: title.to_owned(),
        username: format!("user-of-{title}"),
        url: format!("https://{title}.example"),
        note: String::new(),
    }
}

/// マスターパスワードと 6 桁の種を登録し、言われた手段だけを選んだ入れ物（閉じた状態）。
pub(super) fn vault_with(settings: UnlockSettings) -> (Vault<MemoryBackend>, OneTimeKey) {
    let mut vault = Vault::new(MemoryBackend::new());
    vault.set_master_password(None, MASTER, NOW).unwrap();
    let key = vault.enroll_totp(NOW).unwrap();
    vault.change_unlock_settings(settings, NOW).unwrap();
    (vault, key)
}

/// マスターパスワードだけを選んだ入れ物（閉じた状態）。
pub(super) fn vault_with_master(relock_after_secs: u64) -> Vault<MemoryBackend> {
    vault_with(UnlockSettings {
        master_password: true,
        relock_after_secs,
        ..UnlockSettings::default()
    })
    .0
}

/// マスターパスワードだけで解錠を試みる。
pub(super) fn master_attempt(typed: &str, now: u64) -> UnlockAttempt<'_> {
    UnlockAttempt {
        master_password: Some(typed),
        totp_code: None,
        biometric: &BIOMETRIC_NG,
        now,
    }
}
