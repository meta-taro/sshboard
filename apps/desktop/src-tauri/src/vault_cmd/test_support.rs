//! テストの道具。**出てくる値は、どれも見て分かる偽物です。**

use std::sync::Mutex;

use sshboard_credentials::vault::{
    BiometricAvailability, BiometricCheck, MemoryBackend, UnlockAttempt, UnlockSettings, Vault,
};

use super::clipboard::Clipboard;

/// テストの「いま」（UNIX 秒）。
pub const NOW: u64 = 1_000_000;
/// テストで使うマスターパスワード（偽物）。
pub const MASTER: &str = "correct horse";
/// テストで使う項目のパスワード（偽物）。
pub const SAMPLE_PASSWORD: &str = "sample-password-not-real";

/// 言われたとおりに答える、偽の生体認証。
pub struct Fake {
    pub is_available: bool,
    pub passes: bool,
}

impl BiometricCheck for Fake {
    fn availability(&self) -> BiometricAvailability {
        if self.is_available {
            BiometricAvailability::Available
        } else {
            BiometricAvailability::Unavailable {
                reason: "読み取り装置がありません".to_owned(),
            }
        }
    }

    fn confirm(&self) -> Result<(), String> {
        if self.passes {
            Ok(())
        } else {
            Err("取り消されました".to_owned())
        }
    }
}

pub const WORKING: Fake = Fake {
    is_available: true,
    passes: true,
};

/// 何も選ばれていない入れ物。
pub fn fresh_vault() -> Vault<MemoryBackend> {
    Vault::new(MemoryBackend::default())
}

/// 生体認証だけを選んだ入れ物（閉じた状態）。
pub fn vault_with_biometric() -> Vault<MemoryBackend> {
    let mut vault = fresh_vault();
    let settings = UnlockSettings {
        biometric: true,
        ..UnlockSettings::default()
    };
    vault
        .change_unlock_settings(settings, &WORKING, NOW)
        .unwrap();
    vault
}

/// 生体認証だけを選び、「いま」開けてある入れ物。
pub fn open_vault() -> Vault<MemoryBackend> {
    let mut vault = vault_with_biometric();
    vault
        .unlock(UnlockAttempt {
            master_password: None,
            totp_code: None,
            biometric: &WORKING,
            now: NOW,
        })
        .unwrap();
    vault
}

/// メモリの中だけのクリップボード。
#[derive(Default)]
pub struct FakeClipboard {
    held: Mutex<Option<String>>,
    is_broken: bool,
}

impl FakeClipboard {
    /// 書き込みが失敗するクリップボード。
    pub fn broken() -> Self {
        Self {
            is_broken: true,
            ..Self::default()
        }
    }

    pub fn text(&self) -> Option<String> {
        self.held.lock().unwrap().clone()
    }

    pub fn put(&self, text: &str) {
        *self.held.lock().unwrap() = Some(text.to_owned());
    }
}

impl Clipboard for FakeClipboard {
    fn write(&self, text: &str) -> Result<(), String> {
        if self.is_broken {
            return Err("テスト用に失敗させています".to_owned());
        }
        self.put(text);
        Ok(())
    }

    fn read(&self) -> Result<Option<String>, String> {
        Ok(self.text())
    }

    fn clear(&self) -> Result<(), String> {
        *self.held.lock().unwrap() = None;
        Ok(())
    }
}
