//! **パスワード管理の解錠の口。**いまあるのは、生体認証が使えるかを聞く口と、解錠の口だけです
//! （一覧や設定の画面は、まだありません）。
//!
//! **生体認証の「通った」を作れるのは、人の画面に出る OS の窓だけ**です。
//! この口は画面からしか呼べず、AI の側（MCP）には同じ名前の道具を置いていません。
//! 引数で「通ったことにする」こともできません —— 本物の窓（[`OsBiometric`]）を、
//! ここで作って渡しています。

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sshboard_credentials::vault::{
    BiometricAvailability, BiometricCheck, OsBiometric, SecretBackend, UnlockAttempt, Vault,
};
use sshboard_credentials::SecretStore;
use tauri::{AppHandle, State};

/// OS の窓に出る「何のために聞いているか」。
const UNLOCK_REASON: &str = "パスワード管理を開く";

/// パスワード管理の入れ物（解錠の状態も、この中）。アプリに 1 つだけ。
pub struct VaultState(Arc<Mutex<Vault<SecretStore>>>);

impl Default for VaultState {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Vault::open_os())))
    }
}

/// 生体認証が使えるか（画面へ返す形）。使えないときは、理由が付きます。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BiometricStatus {
    pub available: bool,
    pub reason: Option<String>,
}

fn status_of(availability: BiometricAvailability) -> BiometricStatus {
    match availability {
        BiometricAvailability::Available => BiometricStatus {
            available: true,
            reason: None,
        },
        BiometricAvailability::Unavailable { reason } => BiometricStatus {
            available: false,
            reason: Some(reason),
        },
    }
}

fn now_secs() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| "この機械の時計が 1970 年より前を指しています".to_owned())
}

/// 本物の生体認証。Windows では、アプリの窓の前に OS の窓を出します。
fn os_biometric(app: &AppHandle) -> OsBiometric {
    let biometric = OsBiometric::new(UNLOCK_REASON);
    #[cfg(windows)]
    {
        use tauri::Manager;
        let handle = app
            .get_webview_window("main")
            .and_then(|window| window.hwnd().ok());
        if let Some(handle) = handle {
            return biometric.with_parent_window(handle.0 as isize);
        }
    }
    #[cfg(not(windows))]
    let _ = app;
    biometric
}

/// 解錠する。断られたら、人が読める文を返します。
fn unlock_with<B: SecretBackend>(
    vault: &mut Vault<B>,
    biometric: &dyn BiometricCheck,
    master_password: Option<&str>,
    totp_code: Option<&str>,
    now: u64,
) -> Result<(), String> {
    vault
        .unlock(UnlockAttempt {
            master_password,
            totp_code,
            biometric,
            now,
        })
        .map_err(|error| error.to_string())
}

/// いま、この機械で生体認証を使えるか。**窓は出ません。**
#[tauri::command]
pub async fn vault_biometric_available(app: AppHandle) -> Result<BiometricStatus, String> {
    let biometric = os_biometric(&app);
    // Windows は OS に聞いて待つので、画面を描くスレッドを止めない所で呼びます。
    tauri::async_runtime::spawn_blocking(move || status_of(biometric.availability()))
        .await
        .map_err(|error| error.to_string())
}

/// 解錠する。選ばれている手段が全部通ったときだけ開きます。
///
/// 生体認証が選ばれていれば、**ほかの手段が通ったあとで** OS の窓が出ます。
/// 人が答えるまで戻らないので、画面を描くスレッドを止めない所で待ちます。
#[tauri::command]
pub async fn vault_unlock(
    master_password: Option<String>,
    totp_code: Option<String>,
    app: AppHandle,
    state: State<'_, VaultState>,
) -> Result<(), String> {
    let vault = Arc::clone(&state.0);
    let biometric = os_biometric(&app);
    let now = now_secs()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut vault = vault.lock().map_err(|error| error.to_string())?;
        unlock_with(
            &mut vault,
            &biometric,
            master_password.as_deref(),
            totp_code.as_deref(),
            now,
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use sshboard_credentials::vault::{MemoryBackend, UnlockSettings};

    use super::*;

    /// テストの「いま」（UNIX 秒）。
    const NOW: u64 = 1_000_000;

    /// 言われたとおりに答える、偽の生体認証。
    struct Fake {
        is_available: bool,
        passes: bool,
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

    const WORKING: Fake = Fake {
        is_available: true,
        passes: true,
    };

    /// 生体認証だけを選んだ入れ物（閉じた状態）。
    fn vault_with_biometric() -> Vault<MemoryBackend> {
        let mut vault = Vault::new(MemoryBackend::default());
        let settings = UnlockSettings {
            biometric: true,
            ..UnlockSettings::default()
        };
        vault
            .change_unlock_settings(settings, &WORKING, NOW)
            .unwrap();
        vault
    }

    #[test]
    fn 使えるときは_理由を付けない() {
        let status = status_of(BiometricAvailability::Available);

        assert_eq!(
            status,
            BiometricStatus {
                available: true,
                reason: None
            }
        );
    }

    #[test]
    fn 使えないときは_理由を画面へ渡す() {
        let status = status_of(BiometricAvailability::Unavailable {
            reason: "読み取り装置がありません".to_owned(),
        });

        assert!(!status.available);
        assert_eq!(status.reason.as_deref(), Some("読み取り装置がありません"));
    }

    #[test]
    fn 窓で通れば_開く() {
        let mut vault = vault_with_biometric();

        unlock_with(&mut vault, &WORKING, None, None, NOW).unwrap();

        assert!(vault.is_unlocked(NOW));
    }

    #[test]
    fn 窓で取り消せば_開かず_理由が返る() {
        let mut vault = vault_with_biometric();
        let cancelling = Fake {
            is_available: true,
            passes: false,
        };

        let refused = unlock_with(&mut vault, &cancelling, None, None, NOW);

        assert!(refused.unwrap_err().contains("取り消されました"));
        assert!(!vault.is_unlocked(NOW));
    }

    #[test]
    fn 使えなくなっていたら_開かず_理由が返る() {
        let mut vault = vault_with_biometric();
        let gone = Fake {
            is_available: false,
            passes: true,
        };

        let refused = unlock_with(&mut vault, &gone, None, None, NOW);

        assert!(refused.unwrap_err().contains("読み取り装置がありません"));
        assert!(!vault.is_unlocked(NOW));
    }

    #[test]
    fn 手段が選ばれていなければ_生体認証が通っても開かない() {
        let mut vault = Vault::new(MemoryBackend::default());

        let refused = unlock_with(&mut vault, &WORKING, None, None, NOW);

        assert!(refused.is_err());
        assert!(!vault.is_unlocked(NOW));
    }
}
