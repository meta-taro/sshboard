//! 解錠と、その設定。

use super::test_support::{
    draft, master_attempt, only_totp, totp_attempt, vault_with, vault_with_master, wrong_code,
    BIOMETRIC_NG, BIOMETRIC_OK, MASTER, NOW, STEP,
};
use super::*;

// ── 設定 ──────────────────────────────────────────────

#[test]
fn 設定が無ければ_何も選ばれていない既定() {
    let vault = Vault::new(MemoryBackend::new());

    let settings = vault.unlock_settings().unwrap();

    assert_eq!(settings, UnlockSettings::default());
    assert!(!settings.has_factor());
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 最初の_1_回は_解錠なしで設定できる() {
    let mut vault = Vault::new(MemoryBackend::new());
    let chosen = UnlockSettings {
        biometric: true,
        relock_after_secs: 120,
        ..UnlockSettings::default()
    };

    vault
        .change_unlock_settings(chosen, &BIOMETRIC_OK, NOW)
        .unwrap();

    assert_eq!(vault.unlock_settings().unwrap(), chosen);
    // **設定しただけでは開かない。**
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 設定の_json_の形() {
    let vault = vault_with_master(120);

    let stored: serde_json::Value =
        serde_json::from_str(&vault.backend().get(SETTINGS_KEY).unwrap()).unwrap();

    assert_eq!(
        stored,
        serde_json::json!({
            "biometric": false,
            "master_password": true,
            "totp": false,
            "relock_after_secs": 120,
        })
    );
}

#[test]
fn いちど選んだあとは_解錠しないと設定を変えられない() {
    let mut vault = vault_with_master(300);
    let weaker = UnlockSettings::default();

    assert!(matches!(
        vault.change_unlock_settings(weaker, &BIOMETRIC_OK, NOW),
        Err(VaultError::Locked)
    ));
    assert!(vault.unlock_settings().unwrap().master_password);

    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    vault
        .change_unlock_settings(weaker, &BIOMETRIC_OK, NOW)
        .unwrap();
    assert_eq!(vault.unlock_settings().unwrap(), weaker);
    // 手段を全部外したら、開いたままにしない。
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 登録していない手段は選べない() {
    let mut vault = Vault::new(MemoryBackend::new());
    let master = UnlockSettings {
        master_password: true,
        ..UnlockSettings::default()
    };

    assert!(matches!(
        vault.change_unlock_settings(master, &BIOMETRIC_OK, NOW),
        Err(VaultError::FactorNotReady(Factor::MasterPassword))
    ));
    assert!(matches!(
        vault.change_unlock_settings(only_totp(), &BIOMETRIC_OK, NOW),
        Err(VaultError::FactorNotReady(Factor::Totp))
    ));
    assert!(!vault.unlock_settings().unwrap().has_factor());
}

#[test]
fn 設定が壊れていたら_開かずに断る() {
    let mut vault = vault_with_master(300);
    vault.backend().set(SETTINGS_KEY, "こわれている").unwrap();

    assert!(matches!(
        vault.unlock(master_attempt(MASTER, NOW)),
        Err(VaultError::Broken { .. })
    ));
    assert!(matches!(
        vault.change_unlock_settings(UnlockSettings::default(), &BIOMETRIC_OK, NOW),
        Err(VaultError::Broken { .. })
    ));
}

// ── マスターパスワード ────────────────────────────────

#[test]
fn 置くのはハッシュだけ() {
    let vault = vault_with_master(300);

    let stored = vault.backend().get(MASTER_HASH_KEY).unwrap();

    assert!(stored.starts_with("$argon2id$"));
    assert!(!stored.contains(MASTER));
}

#[test]
fn マスターパスワードが違えば開かない() {
    let mut vault = vault_with_master(300);

    let result = vault.unlock(master_attempt("wrong horse", NOW));

    assert!(matches!(
        result,
        Err(VaultError::WrongMasterPassword { attempts_left: 4 })
    ));
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 選ばれているのに渡されなければ開かない() {
    let mut vault = vault_with_master(300);
    let nothing = UnlockAttempt {
        master_password: None,
        totp_code: None,
        biometric: &BIOMETRIC_OK,
        now: NOW,
    };

    assert!(matches!(
        vault.unlock(nothing),
        Err(VaultError::FactorMissing(Factor::MasterPassword))
    ));
    assert!(!vault.is_unlocked(NOW));
}

#[test]
fn 変えるには_いまのマスターパスワードが要る() {
    let mut vault = vault_with_master(300);

    assert!(matches!(
        vault.set_master_password(None, "new horse", NOW),
        Err(VaultError::CurrentMasterPasswordRequired)
    ));
    assert!(matches!(
        vault.set_master_password(Some("wrong horse"), "new horse", NOW),
        Err(VaultError::WrongMasterPassword { .. })
    ));
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    vault.lock();

    vault
        .set_master_password(Some(MASTER), "new horse", NOW)
        .unwrap();

    assert!(vault.unlock(master_attempt(MASTER, NOW)).is_err());
    vault.unlock(master_attempt("new horse", NOW)).unwrap();
}

#[test]
fn 空のマスターパスワードは置かない() {
    let mut vault = Vault::new(MemoryBackend::new());

    assert!(matches!(
        vault.set_master_password(None, "", NOW),
        Err(VaultError::Invalid { .. })
    ));
    assert!(vault.backend().keys().is_empty());
}

#[test]
fn ほかの手段を選んだあとで足すには_解錠が要る() {
    let mut vault = Vault::new(MemoryBackend::new());
    let enrolled_at = NOW - 2 * STEP;
    let key = vault.begin_totp_enrollment(enrolled_at).unwrap();
    vault
        .confirm_totp_enrollment(&key.code_at(enrolled_at), enrolled_at)
        .unwrap();

    assert!(matches!(
        vault.set_master_password(None, MASTER, NOW),
        Err(VaultError::Locked)
    ));

    vault.unlock(totp_attempt(&key.code_at(NOW), NOW)).unwrap();
    vault.set_master_password(None, MASTER, NOW).unwrap();
    assert!(vault.backend().get(MASTER_HASH_KEY).is_ok());
}

// ── 6 桁 ──────────────────────────────────────────────

#[test]
fn 合う_6_桁で開き_同じ数字は_2_度使えない() {
    let (mut vault, key) = vault_with(only_totp());
    let code = key.code_at(NOW);

    vault.unlock(totp_attempt(&code, NOW)).unwrap();
    assert!(vault.is_unlocked(NOW));
    vault.lock();

    assert!(matches!(
        vault.unlock(totp_attempt(&code, NOW)),
        Err(VaultError::CodeAlreadyUsed)
    ));
    assert!(!vault.is_unlocked(NOW));
    // 数字が変われば、また通る。
    let later = NOW + STEP;
    vault
        .unlock(totp_attempt(&key.code_at(later), later))
        .unwrap();
}

#[test]
fn 置いてある種は_認証アプリと同じ数字を出す() {
    let (vault, key) = vault_with(only_totp());

    let stored = crate::OneTimeKey::from_text(&vault.backend().get(TOTP_SEED_KEY).unwrap())
        .expect("種は base32 で置く");

    assert_eq!(stored.code_at(NOW), key.code_at(NOW));
}

#[test]
fn 続けて_5_回違うと止まり_時間が過ぎると戻る() {
    let (mut vault, key) = vault_with(only_totp());
    let wrong = wrong_code(&key.code_at(NOW));

    for left in (1..WRONG_LIMIT).rev() {
        match vault.unlock(totp_attempt(&wrong, NOW)) {
            Err(VaultError::WrongCode { attempts_left }) => assert_eq!(attempts_left, left),
            other => panic!("6 桁が違うと返るはず: {other:?}"),
        }
    }
    assert!(matches!(
        vault.unlock(totp_attempt(&wrong, NOW)),
        Err(VaultError::LockedOut {
            secs_left: LOCKOUT_SECS
        })
    ));

    // **止まっているあいだは、合う数字でも通さない。**
    let during = NOW + STEP;
    assert!(matches!(
        vault.unlock(totp_attempt(&key.code_at(during), during)),
        Err(VaultError::LockedOut { .. })
    ));
    assert!(!vault.is_unlocked(during));

    let after = NOW + LOCKOUT_SECS;
    vault
        .unlock(totp_attempt(&key.code_at(after), after))
        .unwrap();
}

#[test]
fn 通れば_違った回数は戻る() {
    let (mut vault, key) = vault_with(only_totp());
    let wrong = wrong_code(&key.code_at(NOW));
    for _ in 0..WRONG_LIMIT - 1 {
        assert!(vault.unlock(totp_attempt(&wrong, NOW)).is_err());
    }

    vault.unlock(totp_attempt(&key.code_at(NOW), NOW)).unwrap();
    vault.lock();

    assert!(matches!(
        vault.unlock(totp_attempt(&wrong, NOW)),
        Err(VaultError::WrongCode { attempts_left: 4 })
    ));
}

#[test]
fn マスターパスワードの間違いも_同じ回数に数える() {
    let mut vault = vault_with_master(300);
    for _ in 0..WRONG_LIMIT - 1 {
        assert!(vault.unlock(master_attempt("wrong horse", NOW)).is_err());
    }

    assert!(matches!(
        vault.unlock(master_attempt("wrong horse", NOW)),
        Err(VaultError::LockedOut { .. })
    ));
    assert!(matches!(
        vault.unlock(master_attempt(MASTER, NOW + 1)),
        Err(VaultError::LockedOut { .. })
    ));
    assert!(matches!(
        vault.set_master_password(Some(MASTER), "new horse", NOW + 1),
        Err(VaultError::LockedOut { .. })
    ));
}

// ── 手段の組み合わせ ──────────────────────────────────

/// 3 つの手段の、選び方 7 通り（何も選ばないものを除く）。
fn combinations() -> Vec<UnlockSettings> {
    (1u8..8)
        .map(|bits| UnlockSettings {
            biometric: bits & 1 != 0,
            master_password: bits & 2 != 0,
            totp: bits & 4 != 0,
            ..UnlockSettings::default()
        })
        .collect()
}

#[test]
fn 選んだ手段が全部通れば開き_選んでいない手段は要らない() {
    for settings in combinations() {
        let (mut vault, key) = vault_with(settings);
        let code = key.code_at(NOW);
        // 選んでいない手段は、渡さない・通らないものにしておく。
        let biometric = if settings.biometric {
            &BIOMETRIC_OK
        } else {
            &BIOMETRIC_NG
        };
        let attempt = UnlockAttempt {
            master_password: settings.master_password.then_some(MASTER),
            totp_code: settings.totp.then_some(code.as_str()),
            biometric,
            now: NOW,
        };

        vault.unlock(attempt).unwrap();

        assert!(vault.is_unlocked(NOW), "{settings:?}");
    }
}

#[test]
fn 選んだ手段のどれか_1_つでも通らなければ開かない() {
    for settings in combinations() {
        let (mut vault, key) = vault_with(settings);
        let code = key.code_at(NOW);
        let wrong = wrong_code(&code);
        let all_good = UnlockAttempt {
            master_password: Some(MASTER),
            totp_code: Some(&code),
            biometric: &BIOMETRIC_OK,
            now: NOW,
        };

        if settings.biometric {
            let attempt = UnlockAttempt {
                biometric: &BIOMETRIC_NG,
                ..all_good
            };
            assert!(
                matches!(
                    vault.unlock(attempt),
                    Err(VaultError::BiometricRefused { .. })
                ),
                "{settings:?}"
            );
            assert!(!vault.is_unlocked(NOW), "{settings:?}");
        }
        if settings.master_password {
            let attempt = UnlockAttempt {
                master_password: Some("wrong horse"),
                ..all_good
            };
            assert!(
                matches!(
                    vault.unlock(attempt),
                    Err(VaultError::WrongMasterPassword { .. })
                ),
                "{settings:?}"
            );
            assert!(!vault.is_unlocked(NOW), "{settings:?}");
        }
        if settings.totp {
            let attempt = UnlockAttempt {
                totp_code: Some(&wrong),
                ..all_good
            };
            assert!(
                matches!(vault.unlock(attempt), Err(VaultError::WrongCode { .. })),
                "{settings:?}"
            );
            let missing = UnlockAttempt {
                totp_code: None,
                ..all_good
            };
            assert!(
                matches!(
                    vault.unlock(missing),
                    Err(VaultError::FactorMissing(Factor::Totp))
                ),
                "{settings:?}"
            );
            assert!(!vault.is_unlocked(NOW), "{settings:?}");
        }

        // **ほかの手段で落ちた回の 6 桁は、使ったことにしない** —— 同じ数字で通る。
        vault.unlock(all_good).unwrap();
        assert!(vault.is_unlocked(NOW), "{settings:?}");
    }
}

#[test]
fn 手段が選ばれていなければ_解錠も断る() {
    let mut vault = Vault::new(MemoryBackend::new());

    assert!(matches!(
        vault.unlock(master_attempt(MASTER, NOW)),
        Err(VaultError::NoFactorConfigured)
    ));
    assert!(!vault.is_unlocked(NOW));
}

// ── 開けたままにしておく長さ ──────────────────────────

#[test]
fn 時間が過ぎると閉じる() {
    let mut vault = vault_with_master(60);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    assert_eq!(vault.reveal(&added.id, NOW + 59).unwrap().expose(), "pw-1");
    assert!(vault.is_unlocked(NOW + 59));

    assert!(!vault.is_unlocked(NOW + 60));
    assert!(matches!(
        vault.reveal(&added.id, NOW + 60),
        Err(VaultError::Locked)
    ));
}

#[test]
fn 時計が巻き戻っていたら_開いているとは見なさない() {
    let mut vault = vault_with_master(60);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    assert!(!vault.is_unlocked(NOW - 1));
}

#[test]
fn ゼロなら_開くたびに聞く() {
    let mut vault = vault_with_master(0);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    // 足す・直すでは閉じない。閉じるのは、パスワードを開いたとき。
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault
        .update(&added.id, LoginChange::default(), None, NOW)
        .unwrap();

    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-1");

    assert!(matches!(
        vault.reveal(&added.id, NOW),
        Err(VaultError::Locked)
    ));
}

#[test]
fn ゼロのとき_解錠してから開かずに置いた分は_短い時間で閉じる() {
    let mut vault = vault_with_master(0);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    assert!(matches!(
        vault.reveal(&added.id, NOW + ONE_SHOT_WINDOW_SECS),
        Err(VaultError::Locked)
    ));
}

#[test]
fn 長さを変えると_いま開いている分にも効く() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let shorter = UnlockSettings {
        relock_after_secs: 10,
        ..vault.unlock_settings().unwrap()
    };

    vault
        .change_unlock_settings(shorter, &BIOMETRIC_OK, NOW + 1)
        .unwrap();

    assert!(vault.is_unlocked(NOW + 9));
    assert!(!vault.is_unlocked(NOW + 10));
}

#[test]
fn 閉じると開かない() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    vault.lock();

    assert!(!vault.is_unlocked(NOW));
    assert!(matches!(
        vault.reveal(&added.id, NOW),
        Err(VaultError::Locked)
    ));
}

// ── 使っているあいだ、開けたままにする ─────────────────────────

#[test]
fn 使っているあいだは_閉じるまでの時間が延びる() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    vault.keep_open(NOW + 200);

    // 解錠から 300 秒を過ぎても、最後に使ってから 300 秒までは開いている。
    assert!(vault.is_unlocked(NOW + 499));
    assert!(!vault.is_unlocked(NOW + 500));
}

#[test]
fn 閉じたあとに使っても_開かない() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    // 時間が過ぎて閉じた。
    vault.keep_open(NOW + 300);
    assert!(!vault.is_unlocked(NOW + 300));

    // 自分で閉じた。
    vault.unlock(master_attempt(MASTER, NOW + 400)).unwrap();
    vault.lock();
    vault.keep_open(NOW + 401);
    assert!(!vault.is_unlocked(NOW + 401));
}

#[test]
fn 毎回聞く設定では_使っても延びない() {
    let mut vault = vault_with_master(0);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    vault.keep_open(NOW + ONE_SHOT_WINDOW_SECS - 1);

    assert!(!vault.is_unlocked(NOW + ONE_SHOT_WINDOW_SECS));
}

#[test]
fn 時計が巻き戻っていたら_延ばさない() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    vault.keep_open(NOW - 10);

    assert!(vault.is_unlocked(NOW + 299));
    assert!(!vault.is_unlocked(NOW + 300));
}
