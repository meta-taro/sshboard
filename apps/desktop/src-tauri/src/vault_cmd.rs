//! **パスワード管理の口**（画面の「パスワード」の面が呼びます）。
//!
//! - この口は**画面からしか呼べません。**AI の側（MCP）には、同じ名前の道具を置いていません。
//! - **生体認証の「通った」を作れるのは、人の画面に出る OS の窓だけ**です。
//!   引数で「通ったことにする」ことはできません —— 本物の窓（[`OsBiometric`]）を、
//!   ここで作って渡しています。
//! - **パスワードの面を出しているあいだ、画面の撮影は面ごと伏せます**（[`on_screen`]）。
//!   AI が「伏せずに撮る」と頼んでも、ここは伏せます。
//!
//! 断った理由は文ではなく符丁で返し、文は画面の側で組みます（[`failure::VaultFailure`]）。

pub mod ai_use;
pub mod clipboard;
pub mod entries;
pub mod failure;
pub mod settings;
#[cfg(test)]
mod test_support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sshboard_credentials::vault::{
    BiometricAvailability, BiometricCheck, OsBiometric, SecretBackend, UnlockAttempt, Vault,
    VaultError, MASTER_HASH_KEY,
};
use sshboard_credentials::SecretStore;
use tauri::{AppHandle, State};

use failure::VaultFailure;

/// OS の窓に出る「何のために聞いているか」。
const UNLOCK_REASON: &str = "パスワード管理を開く";

/// パスワード管理の入れ物（解錠の状態も、この中）。アプリに 1 つだけ。
pub struct VaultState(Arc<Mutex<Vault<SecretStore>>>);

impl VaultState {
    /// 同じ 1 つの入れ物を、実行体（AI が保存したパスワードを使う口）へ渡す。
    ///
    /// **解錠の状態は、画面と同じもの**です。画面で開ければ使え、閉じれば使えません。
    pub fn shared(&self) -> Arc<Mutex<Vault<SecretStore>>> {
        Arc::clone(&self.0)
    }
}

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

fn now_secs() -> Result<u64, VaultFailure> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .map_err(|_| VaultFailure::clock())
}

/// **パスワードの面が、いま画面に出ているか。**出ているあいだ、撮影は面ごと伏せます。
static ON_SCREEN: AtomicBool = AtomicBool::new(false);

/// 撮影の口が見る。**出ていれば、頼まれなくても伏せて撮る。**
pub fn on_screen() -> bool {
    ON_SCREEN.load(Ordering::SeqCst)
}

/// 撮るときに伏せるか。パスワードの面が出ていれば、AI が「伏せない」と頼んでも伏せます。
///
/// **保存したパスワードを使ってよいかの窓が出ているあいだも同じ**です
/// （その窓の中に、解錠の欄が出ることがあります）。
pub fn covers(redact_asked: bool) -> bool {
    covers_when(redact_asked, on_screen(), ai_use::asking())
}

/// 同じ判定を、状態を渡して（どれか 1 つでも真なら伏せる）。
pub(crate) fn covers_when(redact_asked: bool, panel_shown: bool, asking_to_use: bool) -> bool {
    redact_asked || panel_shown || asking_to_use
}

/// 画面が「パスワードの面を出す／しまう」を伝える。**出す前に呼び、返ってから描きます。**
#[tauri::command]
pub fn vault_screen(shown: bool) {
    ON_SCREEN.store(shown, Ordering::SeqCst);
}

/// 解錠の状態と設定（画面へ返す形）。**秘密は入っていません。**
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub unlocked: bool,
    pub biometric: bool,
    pub master_password: bool,
    pub totp: bool,
    /// 手段が 1 つでも選ばれているか。**まだなら、最初の設定を案内します。**
    pub has_factor: bool,
    /// マスターパスワードが置いてあるか（変えるときに、いまのものを聞くため）。
    pub master_password_stored: bool,
    /// 使わないまま、この秒数が過ぎると閉じます。
    pub relock_after_secs: u64,
}

pub(crate) fn status_in<B: SecretBackend>(
    vault: &Vault<B>,
    now: u64,
) -> Result<VaultStatus, VaultFailure> {
    let settings = vault.unlock_settings()?;
    Ok(VaultStatus {
        unlocked: vault.is_unlocked(now),
        biometric: settings.biometric,
        master_password: settings.master_password,
        totp: settings.totp,
        has_factor: settings.has_factor(),
        master_password_stored: vault.backend().get(MASTER_HASH_KEY).is_ok(),
        relock_after_secs: settings.relock_after_secs,
    })
}

/// 開いていなければ断る。**閉じているのか、手段がまだ無いのかを分けます。**
pub(crate) fn require_open<B: SecretBackend>(
    vault: &Vault<B>,
    now: u64,
) -> Result<(), VaultFailure> {
    if vault.is_unlocked(now) {
        return Ok(());
    }
    Err(VaultFailure::from(
        if vault.unlock_settings()?.has_factor() {
            VaultError::Locked
        } else {
            VaultError::NoFactorConfigured
        },
    ))
}

/// 入れ物を借りて 1 つ仕事をする。**OS のストアを待つので、画面を描くスレッドの外で。**
pub(crate) async fn with_vault<T, W>(state: &VaultState, work: W) -> Result<T, VaultFailure>
where
    T: Send + 'static,
    W: FnOnce(&mut Vault<SecretStore>, u64) -> Result<T, VaultFailure> + Send + 'static,
{
    let vault = Arc::clone(&state.0);
    let now = now_secs()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut vault = vault
            .lock()
            .map_err(|error| VaultFailure::internal(error.to_string()))?;
        work(&mut vault, now)
    })
    .await
    .map_err(|error| VaultFailure::internal(error.to_string()))?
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

/// 解錠する。
fn unlock_with<B: SecretBackend>(
    vault: &mut Vault<B>,
    biometric: &dyn BiometricCheck,
    master_password: Option<&str>,
    totp_code: Option<&str>,
    now: u64,
) -> Result<(), VaultFailure> {
    vault
        .unlock(UnlockAttempt {
            master_password,
            totp_code,
            biometric,
            now,
        })
        .map_err(VaultFailure::from)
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

/// 解錠の状態と設定。**閉じていても読めます**（どの欄を出すかを決めるため）。
#[tauri::command]
pub async fn vault_status(state: State<'_, VaultState>) -> Result<VaultStatus, VaultFailure> {
    with_vault(&state, |vault, now| status_in(vault, now)).await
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
) -> Result<(), VaultFailure> {
    let biometric = os_biometric(&app);
    with_vault(&state, move |vault, now| {
        unlock_with(
            vault,
            &biometric,
            master_password.as_deref(),
            totp_code.as_deref(),
            now,
        )
    })
    .await
}

/// 閉じる（人が押した・しばらく使わなかった・画面を伏せた）。
#[tauri::command]
pub async fn vault_lock(state: State<'_, VaultState>) -> Result<(), VaultFailure> {
    with_vault(&state, |vault, _| {
        vault.lock();
        Ok(())
    })
    .await
}

/// 人がパスワードの面を使っている（閉じるまでの時間を数え直す）。まだ開いているかを返します。
#[tauri::command]
pub async fn vault_touch(state: State<'_, VaultState>) -> Result<bool, VaultFailure> {
    with_vault(&state, |vault, now| {
        vault.keep_open(now);
        Ok(vault.is_unlocked(now))
    })
    .await
}

#[cfg(test)]
mod tests {
    use sshboard_credentials::vault::MemoryBackend;

    use super::test_support::{fresh_vault, open_vault, vault_with_biometric, Fake, NOW, WORKING};
    use super::*;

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

        let refused = refused.unwrap_err();
        assert_eq!(refused.code, "biometricRefused");
        assert_eq!(refused.detail.as_deref(), Some("取り消されました"));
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

        let refused = refused.unwrap_err();
        assert_eq!(refused.code, "biometricUnavailable");
        assert_eq!(refused.detail.as_deref(), Some("読み取り装置がありません"));
        assert!(!vault.is_unlocked(NOW));
    }

    #[test]
    fn 手段が選ばれていなければ_生体認証が通っても開かない() {
        let mut vault = Vault::new(MemoryBackend::default());

        let refused = unlock_with(&mut vault, &WORKING, None, None, NOW);

        assert_eq!(refused.unwrap_err().code, "noFactor");
        assert!(!vault.is_unlocked(NOW));
    }

    #[test]
    fn 何も選ばれていなければ_最初の設定が要ると分かる() {
        let status = status_in(&fresh_vault(), NOW).unwrap();

        assert!(!status.has_factor);
        assert!(!status.unlocked);
        assert!(!status.master_password_stored);
    }

    #[test]
    fn 状態は_camel_case_で画面へ渡る() {
        let sent = serde_json::to_value(status_in(&open_vault(), NOW).unwrap()).unwrap();

        assert_eq!(
            sent,
            serde_json::json!({
                "unlocked": true,
                "biometric": true,
                "masterPassword": false,
                "totp": false,
                "hasFactor": true,
                "masterPasswordStored": false,
                "relockAfterSecs": 300,
            })
        );
    }

    #[test]
    fn 閉じているときと_手段が無いときで_断り方が違う() {
        assert_eq!(
            require_open(&vault_with_biometric(), NOW).unwrap_err().code,
            "locked"
        );
        assert_eq!(
            require_open(&fresh_vault(), NOW).unwrap_err().code,
            "noFactor"
        );
        assert!(require_open(&open_vault(), NOW).is_ok());
    }

    #[test]
    fn パスワードの面が出ているあいだは_頼まれなくても伏せて撮る() {
        vault_screen(false);
        assert!(!covers(false), "面が出ていないのに伏せている");
        assert!(covers(true));

        vault_screen(true);
        assert!(on_screen());
        assert!(covers(false), "面が出ているのに、伏せずに撮れる");

        vault_screen(false);
        assert!(!on_screen(), "面をしまったのに、伏せたまま");
    }
}
