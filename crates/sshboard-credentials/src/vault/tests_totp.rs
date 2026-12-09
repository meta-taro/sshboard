//! 認証アプリの登録（はじめる → 6 桁で確かめる、の 2 段）。
//!
//! **確かめるまで、種を置かず、6 桁も選びません。**写し損ねた種を置いてしまうと、
//! 人は自分のパスワードを画面から開けなくなります。

use super::test_support::{
    empty_vault, master_attempt, only_totp, totp_attempt, vault_with, wrong_code, MASTER, NOW, STEP,
};
use super::*;
use crate::OneTimeKey;

/// 置いてある種が出す、ある時刻の 6 桁。
fn stored_code(vault: &Vault<MemoryBackend>, at: u64) -> String {
    OneTimeKey::from_text(&vault.backend().get(TOTP_SEED_KEY).unwrap())
        .expect("種は base32 で置く")
        .code_at(at)
}

#[test]
fn はじめただけでは_何も置かず_6_桁も選ばない() {
    let mut vault = empty_vault();

    vault.begin_totp_enrollment(NOW).unwrap();

    assert!(vault.backend().keys().is_empty());
    assert!(!vault.unlock_settings().unwrap().has_factor());
}

#[test]
fn 合う_6_桁で確かめると_種を置いて_6_桁を選ぶ() {
    let mut vault = empty_vault();
    let key = vault.begin_totp_enrollment(NOW).unwrap();

    vault
        .confirm_totp_enrollment(&key.code_at(NOW), NOW)
        .unwrap();

    assert_eq!(stored_code(&vault, NOW), key.code_at(NOW));
    let settings = vault.unlock_settings().unwrap();
    assert!(settings.totp);
    assert!(!settings.master_password && !settings.biometric);
    // **確かめただけでは開かない。**
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 確かめに使った数字は_解錠には使えない() {
    let mut vault = empty_vault();
    let key = vault.begin_totp_enrollment(NOW).unwrap();
    let code = key.code_at(NOW);
    vault.confirm_totp_enrollment(&code, NOW).unwrap();

    assert!(matches!(
        vault.unlock(totp_attempt(&code, NOW)),
        Err(VaultError::CodeAlreadyUsed)
    ));
    let later = NOW + STEP;
    vault
        .unlock(totp_attempt(&key.code_at(later), later))
        .unwrap();
}

#[test]
fn 違う_6_桁なら_何も置かず_もう一度打てる() {
    let mut vault = empty_vault();
    let key = vault.begin_totp_enrollment(NOW).unwrap();
    let wrong = wrong_code(&key.code_at(NOW));

    let result = vault.confirm_totp_enrollment(&wrong, NOW);

    assert!(matches!(result, Err(VaultError::WrongCode { .. })));
    assert!(vault.backend().keys().is_empty());
    assert!(!vault.unlock_settings().unwrap().has_factor());

    vault
        .confirm_totp_enrollment(&key.code_at(NOW), NOW)
        .unwrap();
    assert!(vault.unlock_settings().unwrap().totp);
}

#[test]
fn 登録し直しで違う_6_桁なら_前の種がそのまま生きている() {
    let (mut vault, old_key) = vault_with(only_totp());
    vault
        .unlock(totp_attempt(&old_key.code_at(NOW), NOW))
        .unwrap();
    let old_seed = vault.backend().get(TOTP_SEED_KEY).unwrap();
    let new_key = vault.begin_totp_enrollment(NOW).unwrap();
    let wrong = wrong_code(&new_key.code_at(NOW));

    let result = vault.confirm_totp_enrollment(&wrong, NOW);

    assert!(matches!(result, Err(VaultError::WrongCode { .. })));
    assert_eq!(vault.backend().get(TOTP_SEED_KEY).unwrap(), old_seed);
    assert_eq!(vault.unlock_settings().unwrap(), only_totp());
    vault.lock();
    let later = NOW + STEP;
    vault
        .unlock(totp_attempt(&old_key.code_at(later), later))
        .unwrap();
}

#[test]
fn 登録し直して確かめると_新しい種に替わる() {
    let (mut vault, old_key) = vault_with(only_totp());
    vault
        .unlock(totp_attempt(&old_key.code_at(NOW), NOW))
        .unwrap();
    let new_key = vault.begin_totp_enrollment(NOW).unwrap();

    vault
        .confirm_totp_enrollment(&new_key.code_at(NOW), NOW)
        .unwrap();

    assert_eq!(stored_code(&vault, NOW), new_key.code_at(NOW));
    assert_eq!(vault.unlock_settings().unwrap(), only_totp());
}

#[test]
fn 外してあった_6_桁も_確かめれば選ばれ_ほかの設定は変えない() {
    let chosen = UnlockSettings {
        master_password: true,
        relock_after_secs: 120,
        ..UnlockSettings::default()
    };
    let (mut vault, _) = vault_with(chosen);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let key = vault.begin_totp_enrollment(NOW).unwrap();

    vault
        .confirm_totp_enrollment(&key.code_at(NOW), NOW)
        .unwrap();

    assert_eq!(
        vault.unlock_settings().unwrap(),
        UnlockSettings {
            totp: true,
            ..chosen
        }
    );
}

#[test]
fn はじめていないのに確かめることはできない() {
    let mut vault = empty_vault();

    assert!(matches!(
        vault.confirm_totp_enrollment("123456", NOW),
        Err(VaultError::NoEnrollmentInProgress)
    ));
    assert!(vault.backend().keys().is_empty());
}

#[test]
fn 確かめ終えた種は_もう一度は使えない() {
    let mut vault = empty_vault();
    let key = vault.begin_totp_enrollment(NOW).unwrap();
    vault
        .confirm_totp_enrollment(&key.code_at(NOW), NOW)
        .unwrap();
    let later = NOW + STEP;
    vault
        .unlock(totp_attempt(&key.code_at(later), later))
        .unwrap();

    assert!(matches!(
        vault.confirm_totp_enrollment(&key.code_at(later + STEP), later + STEP),
        Err(VaultError::NoEnrollmentInProgress)
    ));
}

#[test]
fn 手段を選んだあとは_閉じていると_はじめることも確かめることもできない() {
    let (mut vault, old_key) = vault_with(only_totp());

    assert!(matches!(
        vault.begin_totp_enrollment(NOW),
        Err(VaultError::Locked)
    ));

    vault
        .unlock(totp_attempt(&old_key.code_at(NOW), NOW))
        .unwrap();
    let new_key = vault.begin_totp_enrollment(NOW).unwrap();
    let old_seed = vault.backend().get(TOTP_SEED_KEY).unwrap();
    vault.lock();

    assert!(matches!(
        vault.confirm_totp_enrollment(&new_key.code_at(NOW), NOW),
        Err(VaultError::Locked)
    ));
    assert_eq!(vault.backend().get(TOTP_SEED_KEY).unwrap(), old_seed);
}

#[test]
fn 確かめの間違いも_続けば止まる() {
    let mut vault = empty_vault();
    let key = vault.begin_totp_enrollment(NOW).unwrap();
    let wrong = wrong_code(&key.code_at(NOW));
    for _ in 0..WRONG_LIMIT - 1 {
        assert!(matches!(
            vault.confirm_totp_enrollment(&wrong, NOW),
            Err(VaultError::WrongCode { .. })
        ));
    }

    assert!(matches!(
        vault.confirm_totp_enrollment(&wrong, NOW),
        Err(VaultError::LockedOut { .. })
    ));
    assert!(matches!(
        vault.confirm_totp_enrollment(&key.code_at(NOW), NOW),
        Err(VaultError::LockedOut { .. })
    ));
    assert!(vault.backend().keys().is_empty());
}
