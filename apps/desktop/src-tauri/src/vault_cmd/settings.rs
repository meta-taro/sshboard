//! **解錠の設定**（マスターパスワード・認証アプリの 6 桁・生体認証）。
//!
//! **いちど手段を選んだあとは、解錠しているときだけ変えられます。**
//! 最後の 1 つは外せません（外すと、誰でも設定し直せる「最初の 1 回」に戻るため）。

use serde::{Deserialize, Serialize};
use sshboard_credentials::vault::{BiometricCheck, SecretBackend, UnlockSettings, Vault};
use sshboard_credentials::OneTimeKey;
use tauri::{AppHandle, State};

use super::failure::VaultFailure;
use super::{os_biometric, require_open, with_vault, VaultState};
use crate::remote_cmd::{in_groups_of_four, qr_svg};

/// 認証アプリに出る名前。**出先の許可の 2 つ（`sshboard` / `sshboard-register`）と見分けます。**
pub const TOTP_LABEL: &str = "sshboard-passwords";

/// 解錠の手段（画面とやり取りする形）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FactorName {
    Biometric,
    MasterPassword,
    Totp,
}

/// 認証アプリの登録で、画面に出すもの。
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TotpSetup {
    /// 認証アプリに出る名前。
    pub label: &'static str,
    /// QR（SVG）。
    pub qr_svg: String,
    /// カメラが使えないときに手で打つ種（4 文字ずつ区切ったもの）。
    pub manual: String,
}

/// 手段が 1 つでも選ばれたあとは、開いているときだけ通す。
fn require_open_once_configured<B: SecretBackend>(
    vault: &Vault<B>,
    now: u64,
) -> Result<UnlockSettings, VaultFailure> {
    let settings = vault.unlock_settings()?;
    if settings.has_factor() {
        require_open(vault, now)?;
    }
    Ok(settings)
}

/// マスターパスワードを置く・変える。**置いたら、解錠の手段に入れます。**
///
/// 置くのは argon2id のハッシュだけです。すでにあれば、いまのものが要ります。
pub(super) fn set_master_password<B: SecretBackend>(
    vault: &mut Vault<B>,
    current: Option<&str>,
    new: &str,
    now: u64,
) -> Result<(), VaultFailure> {
    let settings = require_open_once_configured(vault, now)?;
    vault.set_master_password(current, new, now)?;
    if !settings.master_password {
        let wanted = UnlockSettings {
            master_password: true,
            ..settings
        };
        // 生体認証を新しく選ぶわけではないので、OS の窓は出ません。
        vault.change_unlock_settings(wanted, &NeverAsked, now)?;
    }
    vault.keep_open(now);
    Ok(())
}

/// 生体認証に触らない設定の変更で渡す。**呼ばれたら、通しません。**
struct NeverAsked;

impl BiometricCheck for NeverAsked {
    fn availability(&self) -> sshboard_credentials::vault::BiometricAvailability {
        sshboard_credentials::vault::BiometricAvailability::Unavailable {
            reason: "この操作では生体認証を使いません".to_owned(),
        }
    }

    fn confirm(&self) -> Result<(), String> {
        Err("この操作では生体認証を使いません".to_owned())
    }
}

/// 手段を入れる・外す。**最後の 1 つは外せません。**
///
/// 生体認証を新しく入れるときは、その場で OS の窓が 1 回出ます
/// （この機械で通らないものを選んで、自分を締め出さないため）。
pub(super) fn set_factor<B: SecretBackend>(
    vault: &mut Vault<B>,
    biometric: &dyn BiometricCheck,
    factor: FactorName,
    enabled: bool,
    now: u64,
) -> Result<(), VaultFailure> {
    let settings = require_open_once_configured(vault, now)?;
    let wanted = match factor {
        FactorName::Biometric => UnlockSettings {
            biometric: enabled,
            ..settings
        },
        FactorName::MasterPassword => UnlockSettings {
            master_password: enabled,
            ..settings
        },
        FactorName::Totp => UnlockSettings {
            totp: enabled,
            ..settings
        },
    };
    if !wanted.has_factor() {
        return Err(VaultFailure::last_factor());
    }
    vault.change_unlock_settings(wanted, biometric, now)?;
    vault.keep_open(now);
    Ok(())
}

/// 認証アプリの登録をはじめる。**種はまだ置きません**（6 桁で確かめてから）。
pub(super) fn begin_totp<B: SecretBackend>(
    vault: &mut Vault<B>,
    now: u64,
) -> Result<(TotpSetup, OneTimeKey), VaultFailure> {
    let key = vault.begin_totp_enrollment(now)?;
    vault.keep_open(now);
    let setup = TotpSetup {
        label: TOTP_LABEL,
        qr_svg: qr_svg(&key.otpauth_uri(TOTP_LABEL)),
        manual: in_groups_of_four(&key.to_text()),
    };
    Ok((setup, key))
}

/// 認証アプリの 6 桁で登録を確かめる。合えば、6 桁が解錠の手段に入ります。
pub(super) fn confirm_totp<B: SecretBackend>(
    vault: &mut Vault<B>,
    code: &str,
    now: u64,
) -> Result<(), VaultFailure> {
    vault.confirm_totp_enrollment(code.trim(), now)?;
    vault.keep_open(now);
    Ok(())
}

/// マスターパスワードを置く・変える。
#[tauri::command]
pub async fn vault_set_master_password(
    current: Option<String>,
    new_password: String,
    state: State<'_, VaultState>,
) -> Result<(), VaultFailure> {
    with_vault(&state, move |vault, now| {
        set_master_password(vault, current.as_deref(), &new_password, now)
    })
    .await
}

/// 手段を入れる・外す。生体認証を入れるときは、**本物の OS の窓**が出ます。
#[tauri::command]
pub async fn vault_set_factor(
    factor: FactorName,
    enabled: bool,
    app: AppHandle,
    state: State<'_, VaultState>,
) -> Result<(), VaultFailure> {
    let biometric = os_biometric(&app);
    with_vault(&state, move |vault, now| {
        set_factor(vault, &biometric, factor, enabled, now)
    })
    .await
}

/// 認証アプリの登録をはじめる（QR を返す）。
///
/// **QR には種が写っています。**この面を出しているあいだ、画面の撮影は面ごと伏せます
/// （`vault_screen`）。
#[tauri::command]
pub async fn vault_totp_begin(state: State<'_, VaultState>) -> Result<TotpSetup, VaultFailure> {
    with_vault(&state, |vault, now| {
        begin_totp(vault, now).map(|(setup, _)| setup)
    })
    .await
}

/// 認証アプリの 6 桁で、登録を確かめる。
#[tauri::command]
pub async fn vault_totp_confirm(
    code: String,
    state: State<'_, VaultState>,
) -> Result<(), VaultFailure> {
    with_vault(&state, move |vault, now| confirm_totp(vault, &code, now)).await
}

#[cfg(test)]
mod tests {
    use sshboard_credentials::vault::{SecretBackend, UnlockAttempt, MASTER_HASH_KEY};

    use super::super::status_in;
    use super::super::test_support::{
        fresh_vault, open_vault, vault_with_biometric, Fake, MASTER, NOW, WORKING,
    };
    use super::*;

    #[test]
    fn 最初にマスターパスワードを置くと_それが手段になる_置くのはハッシュだけ() {
        let mut vault = fresh_vault();

        set_master_password(&mut vault, None, MASTER, NOW).unwrap();

        let status = status_in(&vault, NOW).unwrap();
        assert!(status.master_password && status.has_factor);
        // **設定しただけでは開かない。**
        assert!(!status.unlocked);
        let stored = vault.backend().get(MASTER_HASH_KEY).unwrap();
        assert!(stored.starts_with("$argon2id$"));
        assert!(!stored.contains(MASTER));
    }

    #[test]
    fn 置いたマスターパスワードで_開く() {
        let mut vault = fresh_vault();
        set_master_password(&mut vault, None, MASTER, NOW).unwrap();

        vault
            .unlock(UnlockAttempt {
                master_password: Some(MASTER),
                totp_code: None,
                biometric: &WORKING,
                now: NOW,
            })
            .unwrap();

        assert!(vault.is_unlocked(NOW));
    }

    #[test]
    fn ほかの手段があるとき_閉じたままでは足せない() {
        let mut vault = vault_with_biometric();

        let refused = set_master_password(&mut vault, None, MASTER, NOW).unwrap_err();

        assert_eq!(refused.code, "locked");
        assert!(vault.backend().get(MASTER_HASH_KEY).is_err());
    }

    #[test]
    fn 開いていれば_マスターパスワードを足せる() {
        let mut vault = open_vault();

        set_master_password(&mut vault, None, MASTER, NOW).unwrap();

        let status = status_in(&vault, NOW).unwrap();
        assert!(status.biometric && status.master_password);
    }

    #[test]
    fn 変えるには_いまのものが要る() {
        let mut vault = open_vault();
        set_master_password(&mut vault, None, MASTER, NOW).unwrap();

        let refused = set_master_password(&mut vault, None, "new sample", NOW).unwrap_err();
        assert_eq!(refused.code, "currentMasterPasswordRequired");

        let wrong = set_master_password(&mut vault, Some("wrong"), "new sample", NOW).unwrap_err();
        assert_eq!(wrong.code, "wrongMasterPassword");

        set_master_password(&mut vault, Some(MASTER), "new sample", NOW).unwrap();
    }

    #[test]
    fn 最初に生体認証だけを選べる() {
        let mut vault = fresh_vault();

        set_factor(&mut vault, &WORKING, FactorName::Biometric, true, NOW).unwrap();

        let status = status_in(&vault, NOW).unwrap();
        assert!(status.biometric);
        assert!(!status.master_password && !status.totp);
    }

    #[test]
    fn 生体認証が通らなければ_選ばれない() {
        let mut vault = fresh_vault();
        let cancelling = Fake {
            is_available: true,
            passes: false,
        };

        let refused =
            set_factor(&mut vault, &cancelling, FactorName::Biometric, true, NOW).unwrap_err();

        assert_eq!(refused.code, "biometricRefused");
        assert!(!status_in(&vault, NOW).unwrap().has_factor);
    }

    #[test]
    fn 使えない機械では_生体認証を選べない() {
        let mut vault = fresh_vault();
        let gone = Fake {
            is_available: false,
            passes: true,
        };

        let refused = set_factor(&mut vault, &gone, FactorName::Biometric, true, NOW).unwrap_err();

        assert_eq!(refused.code, "biometricUnavailable");
    }

    #[test]
    fn 最後の_1_つは外せない() {
        let mut vault = open_vault();

        let refused =
            set_factor(&mut vault, &WORKING, FactorName::Biometric, false, NOW).unwrap_err();

        assert_eq!(refused.code, "lastFactor");
        assert!(status_in(&vault, NOW).unwrap().biometric);
        assert!(vault.is_unlocked(NOW));
    }

    #[test]
    fn ほかの手段が残るなら_外せる() {
        let mut vault = open_vault();
        set_master_password(&mut vault, None, MASTER, NOW).unwrap();

        set_factor(&mut vault, &WORKING, FactorName::Biometric, false, NOW).unwrap();

        let status = status_in(&vault, NOW).unwrap();
        assert!(!status.biometric && status.master_password);
    }

    #[test]
    fn 登録していない手段は_入にできない() {
        let mut vault = open_vault();

        let refused = set_factor(&mut vault, &WORKING, FactorName::Totp, true, NOW).unwrap_err();

        assert_eq!(refused.code, "factorNotReady");
        assert_eq!(refused.factor, Some("totp"));
    }

    #[test]
    fn 認証アプリは_qr_を出し_6_桁が合えば手段になる() {
        let mut vault = open_vault();

        let (setup, key) = begin_totp(&mut vault, NOW).unwrap();
        assert!(setup.qr_svg.contains("<svg"));
        assert_eq!(setup.label, TOTP_LABEL);
        assert_eq!(setup.manual.replace(' ', ""), key.to_text());
        // **6 桁が合うまでは、選ばれない。**
        assert!(!status_in(&vault, NOW).unwrap().totp);

        confirm_totp(&mut vault, &key.code_at(NOW), NOW).unwrap();

        assert!(status_in(&vault, NOW).unwrap().totp);
    }

    #[test]
    fn 合わない_6_桁では_手段にならない() {
        let mut vault = open_vault();
        let (_, key) = begin_totp(&mut vault, NOW).unwrap();
        let wrong = if key.code_at(NOW) == "000000" {
            "000001"
        } else {
            "000000"
        };

        let refused = confirm_totp(&mut vault, wrong, NOW).unwrap_err();

        assert_eq!(refused.code, "wrongCode");
        assert!(!status_in(&vault, NOW).unwrap().totp);
    }

    #[test]
    fn 画面は_手段を_camel_case_で名指す() {
        let named: FactorName = serde_json::from_str("\"masterPassword\"").unwrap();
        assert_eq!(named, FactorName::MasterPassword);
        assert!(serde_json::from_str::<FactorName>("\"anything\"").is_err());
    }
}
