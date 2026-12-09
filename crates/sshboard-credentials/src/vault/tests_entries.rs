//! 項目の出し入れ。

use super::index::{entry_key, password_key};
use super::test_support::{
    draft, empty_vault, master_attempt, open_vault, vault_with_master, BIOMETRIC_OK, MASTER, NOW,
};
use super::*;
use crate::SecretError;

/// 無い項目の id。
const NO_SUCH_ID: &str = "0000000000000000";

#[test]
fn 何も無いときの一覧は空() {
    let vault = empty_vault();

    assert!(vault.entries().unwrap().is_empty());
    assert!(vault.titles().unwrap().is_empty());
}

#[test]
fn 足した項目が一覧に出て_パスワードは別の名前に入る() {
    let vault = open_vault();

    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    assert_eq!(added.title, "mail");
    assert_eq!(added.username, "user-of-mail");
    assert_eq!(vault.entries().unwrap(), vec![added.clone()]);
    assert_eq!(
        vault.backend().get(&password_key(&added.id)).unwrap(),
        "pw-1"
    );
    assert!(!vault
        .backend()
        .get(&entry_key(&added.id))
        .unwrap()
        .contains("pw-1"));
}

#[test]
fn id_は_16_進_16_文字で_項目ごとに違う() {
    let vault = open_vault();

    let first = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let second = vault.add(draft("mail"), "pw-2", NOW).unwrap();

    for id in [&first.id, &second.id] {
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
    assert_ne!(first.id, second.id);
}

#[test]
fn 一覧と題は_閉じていても読める() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    vault.lock();

    assert_eq!(vault.entries().unwrap(), vec![added]);
    assert_eq!(vault.titles().unwrap(), vec!["mail".to_owned()]);
}

#[test]
fn titles_は題だけを返す() {
    let vault = open_vault();
    vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.add(draft("bank"), "pw-2", NOW).unwrap();

    let titles = vault.titles().unwrap();

    assert_eq!(titles, vec!["mail".to_owned(), "bank".to_owned()]);
    assert_eq!(titles_of(vault.backend()).unwrap(), titles);
    let joined = titles.join("\n");
    for hidden in ["user-of-", ".example", "pw-1", "pw-2"] {
        assert!(!joined.contains(hidden));
    }
}

#[test]
fn 題が空・パスワードが空なら足さない() {
    let vault = open_vault();
    let before = vault.backend().keys();

    assert!(matches!(
        vault.add(draft("  "), "pw-1", NOW),
        Err(VaultError::Invalid { .. })
    ));
    assert!(matches!(
        vault.add(draft("mail"), "", NOW),
        Err(VaultError::Invalid { .. })
    ));
    assert_eq!(vault.backend().keys(), before);
}

// ── 解錠 ──────────────────────────────────────────────

#[test]
fn 閉じていれば_足せない・直せない・消せない・開けない() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let before = vault.backend().keys();
    vault.lock();

    assert!(matches!(
        vault.add(draft("bank"), "pw-2", NOW),
        Err(VaultError::Locked)
    ));
    assert!(matches!(
        vault.update(&added.id, LoginChange::default(), Some("pw-2"), NOW),
        Err(VaultError::Locked)
    ));
    assert!(matches!(
        vault.remove(&added.id, NOW),
        Err(VaultError::Locked)
    ));
    assert!(matches!(
        vault.reveal(&added.id, NOW),
        Err(VaultError::Locked)
    ));

    assert_eq!(vault.backend().keys(), before);
    assert_eq!(
        vault.backend().get(&password_key(&added.id)).unwrap(),
        "pw-1"
    );
}

#[test]
fn 解錠の手段が選ばれていなければ_黙って通さずに断る() {
    let mut vault = empty_vault();

    assert!(matches!(
        vault.add(draft("mail"), "pw-1", NOW),
        Err(VaultError::NoFactorConfigured)
    ));
    assert!(matches!(
        vault.update(NO_SUCH_ID, LoginChange::default(), None, NOW),
        Err(VaultError::NoFactorConfigured)
    ));
    assert!(matches!(
        vault.remove(NO_SUCH_ID, NOW),
        Err(VaultError::NoFactorConfigured)
    ));
    assert!(matches!(
        vault.reveal(NO_SUCH_ID, NOW),
        Err(VaultError::NoFactorConfigured)
    ));
    assert!(vault.backend().keys().is_empty());
}

#[test]
fn 時間が過ぎたあとは_足せない() {
    let vault = open_vault();

    assert!(matches!(
        vault.add(draft("mail"), "pw-1", NOW + DEFAULT_RELOCK_AFTER_SECS),
        Err(VaultError::Locked)
    ));
}

#[test]
fn 解錠すれば開く() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    let revealed = vault.reveal(&added.id, NOW).unwrap();

    assert_eq!(revealed.expose(), "pw-1");
}

// ── 直す・消す ────────────────────────────────────────

#[test]
fn 無い_id_は無いと返す() {
    let mut vault = open_vault();

    assert!(matches!(
        vault.reveal(NO_SUCH_ID, NOW),
        Err(VaultError::NotFound { .. })
    ));
    assert!(matches!(
        vault.update(NO_SUCH_ID, LoginChange::default(), None, NOW),
        Err(VaultError::NotFound { .. })
    ));
    assert!(matches!(
        vault.remove(NO_SUCH_ID, NOW),
        Err(VaultError::NotFound { .. })
    ));
}

#[test]
fn 欄だけ直すと_ほかの欄とパスワードはそのまま() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let change = LoginChange {
        title: Some("mail (work)".to_owned()),
        note: Some("memo".to_owned()),
        ..LoginChange::default()
    };

    let updated = vault.update(&added.id, change, None, NOW).unwrap();

    assert_eq!(updated.id, added.id);
    assert_eq!(updated.title, "mail (work)");
    assert_eq!(updated.username, added.username);
    assert_eq!(updated.url, added.url);
    assert_eq!(updated.note, "memo");
    assert_eq!(vault.entries().unwrap(), vec![updated]);
    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-1");
}

#[test]
fn 新しいパスワードを渡すと置き換わる() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    vault
        .update(&added.id, LoginChange::default(), Some("pw-2"), NOW)
        .unwrap();

    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-2");
}

#[test]
fn 直すときも_題とパスワードを空にはできない() {
    let vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let blank_title = LoginChange {
        title: Some(String::new()),
        ..LoginChange::default()
    };

    assert!(matches!(
        vault.update(&added.id, blank_title, None, NOW),
        Err(VaultError::Invalid { .. })
    ));
    assert!(matches!(
        vault.update(&added.id, LoginChange::default(), Some(""), NOW),
        Err(VaultError::Invalid { .. })
    ));
    assert_eq!(vault.entries().unwrap(), vec![added]);
}

#[test]
fn 消すと_一覧からも_項目もパスワードも無くなる() {
    let vault = open_vault();
    let kept = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    let removed = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    vault.remove(&removed.id, NOW).unwrap();

    assert_eq!(vault.entries().unwrap(), vec![kept]);
    let keys = vault.backend().keys();
    assert!(!keys.contains(&entry_key(&removed.id)));
    assert!(!keys.contains(&password_key(&removed.id)));
}

#[test]
fn パスワードを消せなかったら_そう伝えて_項目は残す() {
    let vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.backend().break_deletes(&password_key(&added.id));

    let result = vault.remove(&added.id, NOW);

    match result {
        Err(VaultError::PasswordDeleteFailed { id, .. }) => assert_eq!(id, added.id),
        other => panic!("パスワードを消せなかったと返るはず: {other:?}"),
    }
    // **一覧からだけ消えて、パスワードが名無しで残る、を作らない。**
    assert_eq!(vault.entries().unwrap(), vec![added]);
}

#[test]
fn パスワードが先に無くなっていても_項目は消せる() {
    let vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.backend().delete(&password_key(&added.id)).unwrap();

    vault.remove(&added.id, NOW).unwrap();

    assert!(vault.entries().unwrap().is_empty());
}

// ── 出さないもの ──────────────────────────────────────

#[test]
fn debug_とエラーにパスワードが出ない() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let revealed = vault.reveal(&added.id, NOW).unwrap();
    let attempt = UnlockAttempt {
        master_password: Some(MASTER),
        totp_code: Some("123456"),
        biometric: &BIOMETRIC_OK,
        now: NOW,
    };
    let delete_failed = VaultError::PasswordDeleteFailed {
        id: added.id.clone(),
        source: SecretError::Store("答えません".to_owned()),
    };

    let shown = format!(
        "{revealed:?} {attempt:?} {:?} {delete_failed} {delete_failed:?}",
        vault.backend()
    );

    for hidden in ["pw-1", MASTER, "123456"] {
        assert!(!shown.contains(hidden), "{hidden} が出ている");
    }
}
