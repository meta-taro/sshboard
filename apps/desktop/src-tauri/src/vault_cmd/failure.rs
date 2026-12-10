//! **断った理由を、画面へ渡す形。**
//!
//! 画面は 11 の言語で出るので、ここからは文ではなく**符丁**（`code`）と数を渡し、
//! 文は画面の側で組みます。**秘密は 1 文字も載せません**
//! （元の [`VaultError`] が載せていないものだけを写します）。

use serde::Serialize;
use sshboard_credentials::vault::{Factor, VaultError};
use sshboard_credentials::SecretError;

/// 断った理由。`code` で文を選び、数や OS の言った理由は別の欄で渡します。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultFailure {
    /// 理由の符丁。画面の文言の鍵（`vault.error.<code>`）と揃えます。
    pub code: &'static str,
    /// あと何回違うと、しばらく止まるか。
    pub attempts_left: Option<u32>,
    /// あと何秒止まっているか。
    pub secs_left: Option<u64>,
    /// 1 件に置ける長さ。
    pub limit: Option<usize>,
    /// どの手段の話か（`biometric` / `masterPassword` / `totp`）。
    pub factor: Option<&'static str>,
    /// OS が言った理由など。**秘密は入れません。**
    pub detail: Option<String>,
}

impl VaultFailure {
    fn of(code: &'static str) -> Self {
        Self {
            code,
            ..Self::default()
        }
    }

    fn with_detail(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..Self::of(code)
        }
    }

    /// 最後の 1 つの手段を外そうとした。
    pub fn last_factor() -> Self {
        Self::of("lastFactor")
    }

    /// クリップボードへ書けなかった。
    pub fn clipboard(detail: impl Into<String>) -> Self {
        Self::with_detail("clipboard", detail)
    }

    /// 人の答えが、いま出ている問いのものではなかった（問いが入れ替わった・もう無い）。
    pub fn ask_changed() -> Self {
        Self::of("askChanged")
    }

    /// この機械の時計が読めない。
    pub fn clock() -> Self {
        Self::of("clock")
    }

    /// アプリの中の不具合（別の処理が途中で落ちた、など）。
    pub fn internal(detail: impl Into<String>) -> Self {
        Self::with_detail("internal", detail)
    }
}

fn factor_name(factor: Factor) -> &'static str {
    match factor {
        Factor::Biometric => "biometric",
        Factor::MasterPassword => "masterPassword",
        Factor::Totp => "totp",
    }
}

impl From<VaultError> for VaultFailure {
    fn from(error: VaultError) -> Self {
        match error {
            // この OS では、置いてある名前を並べられない（落ちた項目を探せない）。
            VaultError::Store(SecretError::Unsupported) => Self::of("enumerateUnsupported"),
            VaultError::Store(source) => Self::with_detail("store", source.to_string()),
            VaultError::Broken { what } => Self::with_detail("broken", what),
            VaultError::NotFound { .. } => Self::of("notFound"),
            VaultError::Invalid { .. } => Self::of("invalid"),
            VaultError::TooLarge { limit, .. } => Self {
                limit: Some(limit),
                ..Self::of("tooLarge")
            },
            VaultError::NoEnrollmentInProgress => Self::of("noEnrollment"),
            VaultError::Locked => Self::of("locked"),
            VaultError::NoFactorConfigured => Self::of("noFactor"),
            VaultError::FactorMissing(factor) => Self {
                factor: Some(factor_name(factor)),
                ..Self::of("factorMissing")
            },
            VaultError::FactorNotReady(factor) => Self {
                factor: Some(factor_name(factor)),
                ..Self::of("factorNotReady")
            },
            VaultError::WrongMasterPassword { attempts_left } => Self {
                attempts_left: Some(attempts_left),
                ..Self::of("wrongMasterPassword")
            },
            VaultError::CurrentMasterPasswordRequired => Self::of("currentMasterPasswordRequired"),
            VaultError::WrongCode { attempts_left } => Self {
                attempts_left: Some(attempts_left),
                ..Self::of("wrongCode")
            },
            VaultError::CodeAlreadyUsed => Self::of("codeAlreadyUsed"),
            VaultError::BiometricRefused { detail } => {
                Self::with_detail("biometricRefused", detail)
            }
            VaultError::BiometricUnavailable { reason } => {
                Self::with_detail("biometricUnavailable", reason)
            }
            VaultError::LockedOut { secs_left } => Self {
                secs_left: Some(secs_left),
                ..Self::of("lockedOut")
            },
            VaultError::PasswordDeleteFailed { source, .. } => {
                Self::with_detail("passwordDeleteFailed", source.to_string())
            }
            VaultError::Hash(detail) => Self::with_detail("hash", detail),
            VaultError::NoRandom => Self::of("noRandom"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 回数と秒は_数で渡す() {
        let wrong = VaultFailure::from(VaultError::WrongMasterPassword { attempts_left: 3 });
        assert_eq!(wrong.code, "wrongMasterPassword");
        assert_eq!(wrong.attempts_left, Some(3));

        let stopped = VaultFailure::from(VaultError::LockedOut { secs_left: 120 });
        assert_eq!(stopped.code, "lockedOut");
        assert_eq!(stopped.secs_left, Some(120));

        let long = VaultFailure::from(VaultError::TooLarge {
            what: "メモ",
            limit: 1200,
        });
        assert_eq!(long.code, "tooLarge");
        assert_eq!(long.limit, Some(1200));
    }

    #[test]
    fn どの手段かは_名前で渡す() {
        let missing = VaultFailure::from(VaultError::FactorMissing(Factor::Totp));
        assert_eq!(missing.code, "factorMissing");
        assert_eq!(missing.factor, Some("totp"));

        let unready = VaultFailure::from(VaultError::FactorNotReady(Factor::MasterPassword));
        assert_eq!(unready.code, "factorNotReady");
        assert_eq!(unready.factor, Some("masterPassword"));
    }

    #[test]
    fn os_が言った理由は_そのまま添える() {
        let refused = VaultFailure::from(VaultError::BiometricRefused {
            detail: "取り消されました".to_owned(),
        });

        assert_eq!(refused.code, "biometricRefused");
        assert_eq!(refused.detail.as_deref(), Some("取り消されました"));
    }

    #[test]
    fn 画面へは_camel_case_で渡り_無い欄は_null() {
        let sent = serde_json::to_value(VaultFailure::from(VaultError::WrongCode {
            attempts_left: 4,
        }))
        .unwrap();

        assert_eq!(
            sent,
            serde_json::json!({
                "code": "wrongCode",
                "attemptsLeft": 4,
                "secsLeft": null,
                "limit": null,
                "factor": null,
                "detail": null,
            })
        );
    }

    #[test]
    fn 名前を並べられない_os_は_ストアの故障と分けて伝える() {
        let unsupported = VaultFailure::from(VaultError::Store(SecretError::Unsupported));
        assert_eq!(unsupported.code, "enumerateUnsupported");
        assert_eq!(unsupported.detail, None);

        let down = VaultFailure::from(VaultError::Store(SecretError::Store("x".to_owned())));
        assert_eq!(down.code, "store");
    }

    #[test]
    fn 閉じているのと_手段が無いのを_分ける() {
        assert_eq!(VaultFailure::from(VaultError::Locked).code, "locked");
        assert_eq!(
            VaultFailure::from(VaultError::NoFactorConfigured).code,
            "noFactor"
        );
    }
}
