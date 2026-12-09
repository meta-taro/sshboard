//! 項目の出し入れ。

use super::test_support::{draft, master_attempt, vault_with_master, MASTER, NOW};
use super::*;
use crate::SecretError;

fn empty_vault() -> Vault<MemoryBackend> {
    Vault::new(MemoryBackend::new())
}

fn password_key(id: &str) -> String {
    format!("{PASSWORD_KEY_PREFIX}{id}")
}

#[test]
fn 何も無いときの一覧は空() {
    let vault = empty_vault();

    assert!(vault.entries().unwrap().is_empty());
    assert!(vault.titles().unwrap().is_empty());
}

#[test]
fn 足した項目が一覧に出て_パスワードは別の名前に入る() {
    let vault = empty_vault();

    let added = vault.add(draft("mail"), "pw-1").unwrap();

    assert_eq!(added.title, "mail");
    assert_eq!(added.username, "user-of-mail");
    assert_eq!(vault.entries().unwrap(), vec![added.clone()]);
    assert_eq!(
        vault.backend().get(&password_key(&added.id)).unwrap(),
        "pw-1"
    );
    assert!(!vault.backend().get(INDEX_KEY).unwrap().contains("pw-1"));
}

#[test]
fn id_は_16_進_16_文字で_項目ごとに違う() {
    let vault = empty_vault();

    let first = vault.add(draft("mail"), "pw-1").unwrap();
    let second = vault.add(draft("mail"), "pw-2").unwrap();

    for id in [&first.id, &second.id] {
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
    assert_ne!(first.id, second.id);
}

#[test]
fn 目録の_json_の形() {
    let vault = empty_vault();
    let added = vault.add(draft("mail"), "pw-1").unwrap();

    let stored: serde_json::Value =
        serde_json::from_str(&vault.backend().get(INDEX_KEY).unwrap()).unwrap();

    assert_eq!(
        stored,
        serde_json::json!({
            "version": 1,
            "entries": [{
                "id": added.id,
                "title": "mail",
                "username": "user-of-mail",
                "url": "https://mail.example",
                "note": "",
            }],
        })
    );
}

#[test]
fn titles_は題だけを返す() {
    let vault = empty_vault();
    vault.add(draft("mail"), "pw-1").unwrap();
    vault.add(draft("bank"), "pw-2").unwrap();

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
    let vault = empty_vault();

    assert!(matches!(
        vault.add(draft("  "), "pw-1"),
        Err(VaultError::Invalid { .. })
    ));
    assert!(matches!(
        vault.add(draft("mail"), ""),
        Err(VaultError::Invalid { .. })
    ));
    assert!(vault.backend().keys().is_empty());
}

#[test]
fn 目録が書けなかったら_パスワードだけを残さない() {
    let vault = empty_vault();
    vault.backend().break_writes(INDEX_KEY);

    let result = vault.add(draft("mail"), "pw-1");

    assert!(matches!(result, Err(VaultError::Store(_))));
    assert!(vault.backend().keys().is_empty());
}

#[test]
fn 解錠していなければ開かない() {
    let mut vault = vault_with_master(300);
    let added = vault.add(draft("mail"), "pw-1").unwrap();

    assert!(matches!(
        vault.reveal(&added.id, NOW),
        Err(VaultError::Locked)
    ));
}

#[test]
fn 解錠の手段が選ばれていなければ_黙って開かずに断る() {
    let mut vault = empty_vault();
    let added = vault.add(draft("mail"), "pw-1").unwrap();

    assert!(matches!(
        vault.reveal(&added.id, NOW),
        Err(VaultError::NoFactorConfigured)
    ));
}

#[test]
fn 解錠すれば開く() {
    let mut vault = vault_with_master(300);
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    let revealed = vault.reveal(&added.id, NOW).unwrap();

    assert_eq!(revealed.expose(), "pw-1");
}

#[test]
fn 無い_id_は無いと返す() {
    let mut vault = vault_with_master(300);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();

    assert!(matches!(
        vault.reveal("0000000000000000", NOW),
        Err(VaultError::NotFound { .. })
    ));
    assert!(matches!(
        vault.update("0000000000000000", LoginChange::default(), None),
        Err(VaultError::NotFound { .. })
    ));
    assert!(matches!(
        vault.remove("0000000000000000"),
        Err(VaultError::NotFound { .. })
    ));
}

#[test]
fn 欄だけ直すと_ほかの欄とパスワードはそのまま() {
    let mut vault = vault_with_master(300);
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    let change = LoginChange {
        title: Some("mail (work)".to_owned()),
        note: Some("memo".to_owned()),
        ..LoginChange::default()
    };

    let updated = vault.update(&added.id, change, None).unwrap();

    assert_eq!(updated.id, added.id);
    assert_eq!(updated.title, "mail (work)");
    assert_eq!(updated.username, added.username);
    assert_eq!(updated.url, added.url);
    assert_eq!(updated.note, "memo");
    assert_eq!(vault.entries().unwrap(), vec![updated]);
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-1");
}

#[test]
fn 新しいパスワードを渡すと置き換わる() {
    let mut vault = vault_with_master(300);
    let added = vault.add(draft("mail"), "pw-1").unwrap();

    vault
        .update(&added.id, LoginChange::default(), Some("pw-2"))
        .unwrap();

    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-2");
}

#[test]
fn 直すときも_題とパスワードを空にはできない() {
    let vault = empty_vault();
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    let blank_title = LoginChange {
        title: Some(String::new()),
        ..LoginChange::default()
    };

    assert!(matches!(
        vault.update(&added.id, blank_title, None),
        Err(VaultError::Invalid { .. })
    ));
    assert!(matches!(
        vault.update(&added.id, LoginChange::default(), Some("")),
        Err(VaultError::Invalid { .. })
    ));
    assert_eq!(vault.entries().unwrap(), vec![added]);
}

#[test]
fn 消すと_目録からもパスワードも無くなる() {
    let vault = empty_vault();
    let kept = vault.add(draft("bank"), "pw-2").unwrap();
    let removed = vault.add(draft("mail"), "pw-1").unwrap();

    vault.remove(&removed.id).unwrap();

    assert_eq!(vault.entries().unwrap(), vec![kept.clone()]);
    assert_eq!(
        vault.backend().keys(),
        vec![INDEX_KEY.to_owned(), password_key(&kept.id)]
    );
}

#[test]
fn パスワードを消せなかったら_そう伝えて_項目は残す() {
    let vault = empty_vault();
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    vault.backend().break_deletes(&password_key(&added.id));

    let result = vault.remove(&added.id);

    match result {
        Err(VaultError::PasswordDeleteFailed { id, .. }) => assert_eq!(id, added.id),
        other => panic!("パスワードを消せなかったと返るはず: {other:?}"),
    }
    // **目録だけ消えて、パスワードが名無しで残る、を作らない。**
    assert_eq!(vault.entries().unwrap(), vec![added]);
}

#[test]
fn パスワードが先に無くなっていても_項目は消せる() {
    let vault = empty_vault();
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    vault.backend().delete(&password_key(&added.id)).unwrap();

    vault.remove(&added.id).unwrap();

    assert!(vault.entries().unwrap().is_empty());
}

#[test]
fn 目録が壊れていたら_中身を載せずに断る() {
    let vault = empty_vault();
    vault
        .backend()
        .set(INDEX_KEY, "{ pw-1 こわれている")
        .unwrap();

    let error = vault.entries().unwrap_err();

    assert!(matches!(error, VaultError::Broken { .. }));
    assert!(!format!("{error} {error:?}").contains("pw-1"));
    assert!(matches!(vault.titles(), Err(VaultError::Broken { .. })));
    // **壊れた目録の上に書き足して、前の項目を失わせない。**
    assert!(matches!(
        vault.add(draft("mail"), "pw-2"),
        Err(VaultError::Broken { .. })
    ));
}

#[test]
fn debug_とエラーにパスワードが出ない() {
    let mut vault = vault_with_master(300);
    let added = vault.add(draft("mail"), "pw-1").unwrap();
    vault.unlock(master_attempt(MASTER, NOW)).unwrap();
    let revealed = vault.reveal(&added.id, NOW).unwrap();
    let attempt = UnlockAttempt {
        master_password: Some(MASTER),
        totp_code: Some("123456"),
        biometric: &super::test_support::BIOMETRIC_OK,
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
