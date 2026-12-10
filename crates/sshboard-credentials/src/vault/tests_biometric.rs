//! 生体認証を選ぶとき・生体認証で開けるときの約束。
//!
//! ここで確かめるのは、OS の窓を**いつ出すか・出さないか**と、通らなかったときに開かないことです。
//! OS の窓そのもの（指紋や顔）は、偽物では確かめられません（実機で人が見ます）。

use std::cell::Cell;

use super::test_support::{empty_vault, vault_with, wrong_code, MASTER, NOW, STEP};
use super::{
    BiometricAvailability, BiometricCheck, OsBiometric, UnlockAttempt, UnlockSettings, VaultError,
};

/// 使えるか・通すかを言われたとおりに答え、**窓を出した回数を数える**偽物。
struct CountingBiometric {
    is_available: bool,
    passes: bool,
    asked: Cell<u32>,
}

impl CountingBiometric {
    fn new(is_available: bool, passes: bool) -> Self {
        Self {
            is_available,
            passes,
            asked: Cell::new(0),
        }
    }
}

impl BiometricCheck for CountingBiometric {
    fn availability(&self) -> BiometricAvailability {
        if self.is_available {
            BiometricAvailability::Available
        } else {
            BiometricAvailability::Unavailable {
                reason: "この機械には指紋の読み取りがありません".to_owned(),
            }
        }
    }

    fn confirm(&self) -> Result<(), String> {
        self.asked.set(self.asked.get() + 1);
        if self.passes {
            Ok(())
        } else {
            Err("取り消されました".to_owned())
        }
    }
}

fn only_biometric() -> UnlockSettings {
    UnlockSettings {
        biometric: true,
        ..UnlockSettings::default()
    }
}

fn biometric_attempt(biometric: &dyn BiometricCheck, now: u64) -> UnlockAttempt<'_> {
    UnlockAttempt {
        master_password: None,
        totp_code: None,
        biometric,
        now,
    }
}

#[test]
fn 使えない機械では_生体認証を選べない() {
    let mut vault = empty_vault();
    let biometric = CountingBiometric::new(false, true);

    let refused = vault.change_unlock_settings(only_biometric(), &biometric, NOW);

    assert!(matches!(
        refused,
        Err(VaultError::BiometricUnavailable { .. })
    ));
    assert_eq!(biometric.asked.get(), 0, "使えないのに窓を出した");
    assert!(!vault.unlock_settings().unwrap().biometric);
}

#[test]
fn 生体認証を選ぶときは_その場で_1_回通す() {
    let mut vault = empty_vault();
    let biometric = CountingBiometric::new(true, true);

    vault
        .change_unlock_settings(only_biometric(), &biometric, NOW)
        .unwrap();

    assert_eq!(biometric.asked.get(), 1);
    assert!(vault.unlock_settings().unwrap().biometric);
}

#[test]
fn 選ぶときに通らなければ_設定は変わらない() {
    let mut vault = empty_vault();
    let biometric = CountingBiometric::new(true, false);

    let refused = vault.change_unlock_settings(only_biometric(), &biometric, NOW);

    assert!(matches!(refused, Err(VaultError::BiometricRefused { .. })));
    assert_eq!(vault.unlock_settings().unwrap(), UnlockSettings::default());
}

#[test]
fn すでに選んである生体認証は_設定を変えても聞き直さない() {
    let mut vault = empty_vault();
    let biometric = CountingBiometric::new(true, true);
    vault
        .change_unlock_settings(only_biometric(), &biometric, NOW)
        .unwrap();
    vault.unlock(biometric_attempt(&biometric, NOW)).unwrap();
    let asked_before = biometric.asked.get();

    let longer = UnlockSettings {
        relock_after_secs: 900,
        ..only_biometric()
    };
    vault
        .change_unlock_settings(longer, &biometric, NOW + 1)
        .unwrap();

    assert_eq!(biometric.asked.get(), asked_before);
    assert_eq!(vault.unlock_settings().unwrap(), longer);
}

#[test]
fn 生体認証を外すときは_窓を出さない() {
    let (mut vault, key) = vault_with(UnlockSettings {
        biometric: true,
        totp: true,
        ..UnlockSettings::default()
    });
    let biometric = CountingBiometric::new(true, true);
    vault
        .unlock(UnlockAttempt {
            master_password: None,
            totp_code: Some(&key.code_at(NOW)),
            biometric: &biometric,
            now: NOW,
        })
        .unwrap();
    let asked_before = biometric.asked.get();
    let gone = CountingBiometric::new(false, false);

    let without = UnlockSettings {
        totp: true,
        ..UnlockSettings::default()
    };
    vault
        .change_unlock_settings(without, &gone, NOW + 1)
        .unwrap();

    assert_eq!(biometric.asked.get(), asked_before);
    assert_eq!(gone.asked.get(), 0);
    assert!(!vault.unlock_settings().unwrap().biometric);
}

#[test]
fn 選んだあとで使えなくなったら_開かずに断る() {
    let mut vault = empty_vault();
    vault
        .change_unlock_settings(only_biometric(), &CountingBiometric::new(true, true), NOW)
        .unwrap();
    let gone = CountingBiometric::new(false, true);

    let refused = vault.unlock(biometric_attempt(&gone, NOW));

    assert!(matches!(
        refused,
        Err(VaultError::BiometricUnavailable { .. })
    ));
    assert_eq!(gone.asked.get(), 0);
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 生体認証が通らなければ_開かない() {
    let mut vault = empty_vault();
    vault
        .change_unlock_settings(only_biometric(), &CountingBiometric::new(true, true), NOW)
        .unwrap();
    let refusing = CountingBiometric::new(true, false);

    let refused = vault.unlock(biometric_attempt(&refusing, NOW));

    assert!(matches!(refused, Err(VaultError::BiometricRefused { .. })));
    assert_eq!(refusing.asked.get(), 1);
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn ほかの手段で落ちた回には_窓を出さない() {
    let (mut vault, key) = vault_with(UnlockSettings {
        biometric: true,
        master_password: true,
        totp: true,
        ..UnlockSettings::default()
    });
    let biometric = CountingBiometric::new(true, true);

    let wrong_master = vault.unlock(UnlockAttempt {
        master_password: Some("wrong horse"),
        totp_code: Some(&key.code_at(NOW)),
        biometric: &biometric,
        now: NOW,
    });
    let wrong_digits = vault.unlock(UnlockAttempt {
        master_password: Some(MASTER),
        totp_code: Some(&wrong_code(&key.code_at(NOW))),
        biometric: &biometric,
        now: NOW,
    });

    assert!(matches!(
        wrong_master,
        Err(VaultError::WrongMasterPassword { .. })
    ));
    assert!(matches!(wrong_digits, Err(VaultError::WrongCode { .. })));
    assert_eq!(biometric.asked.get(), 0);
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 生体認証で落ちた回の_6_桁は_まだ使える() {
    let (mut vault, key) = vault_with(UnlockSettings {
        biometric: true,
        totp: true,
        ..UnlockSettings::default()
    });
    let code = key.code_at(NOW);

    let refused = vault.unlock(UnlockAttempt {
        master_password: None,
        totp_code: Some(&code),
        biometric: &CountingBiometric::new(true, false),
        now: NOW,
    });
    let opened = vault.unlock(UnlockAttempt {
        master_password: None,
        totp_code: Some(&code),
        biometric: &CountingBiometric::new(true, true),
        now: NOW + 1,
    });

    assert!(matches!(refused, Err(VaultError::BiometricRefused { .. })));
    opened.unwrap();
    assert!(vault.is_unlocked(NOW + 1));
}

#[test]
fn 生体認証を選んでいなければ_使えるかも聞かない() {
    let (mut vault, key) = vault_with(UnlockSettings {
        totp: true,
        ..UnlockSettings::default()
    });
    let gone = CountingBiometric::new(false, false);

    vault
        .unlock(UnlockAttempt {
            master_password: None,
            totp_code: Some(&key.code_at(NOW + STEP)),
            biometric: &gone,
            now: NOW + STEP,
        })
        .unwrap();

    assert_eq!(gone.asked.get(), 0);
}

#[test]
fn 使えない理由は_人が読める文で返る() {
    let unavailable = VaultError::BiometricUnavailable {
        reason: "指紋が登録されていません".to_owned(),
    };

    assert!(unavailable.to_string().contains("指紋が登録されていません"));
}

/// **窓は出ません**（使えるかを OS に聞くだけ）。どの機械でも、答えは 2 つのどちらかで、
/// 使えないなら理由が付いています。
#[test]
fn os_に使えるかを聞いても_落ちない() {
    let os = OsBiometric::new("パスワード管理を開く");

    match os.availability() {
        BiometricAvailability::Available => {}
        BiometricAvailability::Unavailable { reason } => assert!(!reason.is_empty()),
    }
}

/// **実機で人が確かめるためのもの**（OS の窓が出ます）。ふだんは走りません。
///
/// `cargo test -p sshboard-credentials -- --ignored os_の窓`
#[test]
#[ignore = "OS の生体認証の窓が出る。人が実機で走らせて、通す"]
fn os_の窓で通せば_通る() {
    let os = OsBiometric::new("パスワード管理を開く（テスト・通してください）");

    assert_eq!(os.availability(), BiometricAvailability::Available);
    os.confirm().unwrap();
}

/// **実機で人が確かめるためのもの**（OS の窓が出ます。**取り消してください**）。
///
/// `cargo test -p sshboard-credentials -- --ignored os_の窓`
#[test]
#[ignore = "OS の生体認証の窓が出る。人が実機で走らせて、取り消す"]
fn os_の窓で取り消せば_通らない() {
    let os = OsBiometric::new("パスワード管理を開く（テスト・取り消してください）");

    let refused = os.confirm();

    assert!(!refused.unwrap_err().is_empty());
}
