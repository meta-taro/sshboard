//! テストの道具。**出てくる値は、どれも見て分かる偽物です。**

use super::{
    BiometricAvailability, BiometricCheck, LoginDraft, MemoryBackend, UnlockAttempt,
    UnlockSettings, Vault,
};
use crate::OneTimeKey;

/// テストで使うマスターパスワード（偽物）。
pub(super) const MASTER: &str = "correct horse";
/// テストの「いま」（UNIX 秒）。
pub(super) const NOW: u64 = 1_000_000;
/// 6 桁の区切り（秒）。次の数字へ進めるのに使います。
pub(super) const STEP: u64 = 30;
/// 下ごしらえをする時刻。**「いま」の 6 桁を使ってしまわないよう、区切り 3 つぶん前。**
const SETUP_AT: u64 = NOW - 3 * STEP;
/// Windows の資格情報マネージャーが 1 件に許す長さ（2560 バイト＝UTF-16 で 1280 単位）。
/// **テストの置き場所は、みなこの上限を付けます** —— 超える書き込みを 1 つでも作れば落ちる。
pub(super) const WINDOWS_ITEM_UTF16_UNITS: usize = 1280;

/// 言われたとおりに答える、偽の生体認証。**「使えるか」には、いつも使えると答えます。**
pub(super) struct FakeBiometric {
    pub passes: bool,
}

impl BiometricCheck for FakeBiometric {
    fn availability(&self) -> BiometricAvailability {
        BiometricAvailability::Available
    }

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

/// 何も入っていない入れ物（手段も選ばれていない）。
pub(super) fn empty_vault() -> Vault<MemoryBackend> {
    Vault::new(MemoryBackend::with_item_limit(WINDOWS_ITEM_UTF16_UNITS))
}

/// 6 桁だけを選んだ設定。
pub(super) fn only_totp() -> UnlockSettings {
    UnlockSettings {
        totp: true,
        ..UnlockSettings::default()
    }
}

/// 合わない 6 桁（正しいものとは必ず違う）。
pub(super) fn wrong_code(right: &str) -> String {
    if right == "000000" {
        "000001".to_owned()
    } else {
        "000000".to_owned()
    }
}

/// 6 桁だけで解錠を試みる。
pub(super) fn totp_attempt(code: &str, now: u64) -> UnlockAttempt<'_> {
    UnlockAttempt {
        master_password: None,
        totp_code: Some(code),
        biometric: &BIOMETRIC_NG,
        now,
    }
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

/// マスターパスワードと 6 桁の種を登録し、言われた手段だけを選んだ入れ物（閉じた状態）。
pub(super) fn vault_with(settings: UnlockSettings) -> (Vault<MemoryBackend>, OneTimeKey) {
    let mut vault = empty_vault();
    vault.set_master_password(None, MASTER, SETUP_AT).unwrap();
    let key = vault.begin_totp_enrollment(SETUP_AT).unwrap();
    vault
        .confirm_totp_enrollment(&key.code_at(SETUP_AT), SETUP_AT)
        .unwrap();
    // 6 桁が選ばれたので、ここからは解錠しないと設定を変えられない。
    let opened_at = SETUP_AT + STEP;
    vault
        .unlock(totp_attempt(&key.code_at(opened_at), opened_at))
        .unwrap();
    vault
        .change_unlock_settings(settings, &BIOMETRIC_OK, opened_at)
        .unwrap();
    vault.lock();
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

/// 生体認証だけを選び、「いま」開けてある入れ物。項目の出し入れのテスト用。
pub(super) fn open_vault() -> Vault<MemoryBackend> {
    open(MemoryBackend::with_item_limit(WINDOWS_ITEM_UTF16_UNITS))
}

/// 渡された置き場所で、生体認証だけを選び、「いま」開けてある入れ物。
pub(super) fn open<B: super::SecretBackend>(backend: B) -> Vault<B> {
    let mut vault = Vault::new(backend);
    let settings = UnlockSettings {
        biometric: true,
        ..UnlockSettings::default()
    };
    vault
        .change_unlock_settings(settings, &BIOMETRIC_OK, NOW)
        .unwrap();
    vault
        .unlock(UnlockAttempt {
            master_password: None,
            totp_code: None,
            biometric: &BIOMETRIC_OK,
            now: NOW,
        })
        .unwrap();
    vault
}
