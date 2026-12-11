//! **並びから落ちた項目を見つけて戻す。**
//!
//! 2 つのアプリが同時に id の並びを書くと、id が落ちることがあります。
//! 項目とパスワードは残っているので、置いてある名前を並べて、並びへ戻します。
//! **足すだけで、何も消さない。読めないものには触らない。**

use std::collections::BTreeMap;

use super::index::{chunk_key, entry_key, password_key};
use super::test_support::{draft, open, open_vault, NOW};
use super::*;
use crate::SecretError;

/// 並びに載っている id（置いてあるとおりの順）。
fn listed_ids(vault: &Vault<MemoryBackend>) -> Vec<String> {
    let root: serde_json::Value =
        serde_json::from_str(&vault.backend().get(INDEX_KEY).unwrap()).unwrap();
    (0..root["chunks"].as_u64().unwrap() as usize)
        .flat_map(|number| ids_in_chunk(vault, number))
        .collect()
}

fn ids_in_chunk(vault: &Vault<MemoryBackend>, number: usize) -> Vec<String> {
    let chunk: serde_json::Value =
        serde_json::from_str(&vault.backend().get(&chunk_key(number)).unwrap()).unwrap();
    chunk["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect()
}

/// **並びから id を落とす**（もう片方のアプリが、古い並びで上書きした姿）。
fn drop_from_index(vault: &Vault<MemoryBackend>, id: &str) {
    let kept: Vec<String> = listed_ids(vault)
        .into_iter()
        .filter(|listed| listed != id)
        .collect();
    let chunks: Vec<&[String]> = kept.chunks(IDS_PER_CHUNK).collect();
    for (number, ids) in chunks.iter().enumerate() {
        let chunk = serde_json::json!({ "version": 2, "ids": ids });
        vault
            .backend()
            .set(&chunk_key(number), &chunk.to_string())
            .unwrap();
    }
    let root = serde_json::json!({ "version": 2, "chunks": chunks.len() });
    vault.backend().set(INDEX_KEY, &root.to_string()).unwrap();
}

/// 項目を足してから、並びからだけ落とす。
fn add_dropped(vault: &Vault<MemoryBackend>, title: &str) -> LoginEntry {
    let entry = vault.add(draft(title), "pw-1", NOW).unwrap();
    drop_from_index(vault, &entry.id);
    entry
}

/// 置いてあるもの全部（名前と値）。**変わっていないことを確かめるため。**
fn snapshot(vault: &Vault<MemoryBackend>) -> BTreeMap<String, String> {
    vault
        .backend()
        .keys()
        .into_iter()
        .map(|key| {
            let value = vault.backend().get(&key).unwrap();
            (key, value)
        })
        .collect()
}

fn entry_json(id: &str, title: &str) -> String {
    serde_json::json!({
        "version": 1, "id": id, "title": title, "username": "", "url": "", "note": "",
    })
    .to_string()
}

fn titles(vault: &Vault<MemoryBackend>) -> Vec<String> {
    vault.titles().unwrap()
}

fn sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values
}

#[test]
fn 並びから落ちた項目が_一覧へ戻る() {
    let mut vault = open_vault();
    let kept = vault.add(draft("kept"), "pw-1", NOW).unwrap();
    let dropped = add_dropped(&vault, "dropped");
    assert_eq!(titles(&vault), vec!["kept".to_owned()]);

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(
        recovery,
        Recovery {
            titles: vec!["dropped".to_owned()],
            skipped: 0
        }
    );
    assert_eq!(listed_ids(&vault), vec![kept.id, dropped.id.clone()]);
    assert_eq!(vault.reveal(&dropped.id, NOW).unwrap().expose(), "pw-1");
}

#[test]
fn いくつ落ちていても_全部戻る() {
    let vault = open_vault();
    let first = add_dropped(&vault, "first");
    let second = add_dropped(&vault, "second");

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(
        sorted(recovery.titles),
        vec!["first".to_owned(), "second".to_owned()]
    );
    assert_eq!(
        sorted(listed_ids(&vault)),
        sorted(vec![first.id, second.id])
    );
}

#[test]
fn 目録がまだ無くても_戻せる() {
    // 並びごと古い姿（空）で上書きされた。
    let vault = open_vault();
    let dropped = vault.add(draft("alone"), "pw-1", NOW).unwrap();
    vault.backend().delete(INDEX_KEY).unwrap();
    vault.backend().delete(&chunk_key(0)).unwrap();

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(recovery.titles, vec!["alone".to_owned()]);
    assert_eq!(listed_ids(&vault), vec![dropped.id]);
}

#[test]
fn 書きかけの項目は戻さず_触りもしない() {
    let vault = open_vault();
    vault.add(draft("kept"), "pw-1", NOW).unwrap();
    let store = vault.backend();
    // 形が読めない。
    store.set(&entry_key("00000000000000a1"), "{\"ver").unwrap();
    store
        .set(&password_key("00000000000000a1"), "pw-2")
        .unwrap();
    // パスワードが無い（消している途中で止まった姿）。
    let no_password = entry_json("00000000000000a2", "no-password");
    store
        .set(&entry_key("00000000000000a2"), &no_password)
        .unwrap();
    // 知らない版。
    let newer = serde_json::json!({ "version": 99, "id": "00000000000000a3", "title": "newer" });
    store
        .set(&entry_key("00000000000000a3"), &newer.to_string())
        .unwrap();
    store
        .set(&password_key("00000000000000a3"), "pw-3")
        .unwrap();
    // 名前と中の id が食い違う。
    let mismatch = entry_json("00000000000000ff", "mismatch");
    store
        .set(&entry_key("00000000000000a4"), &mismatch)
        .unwrap();
    store
        .set(&password_key("00000000000000a4"), "pw-4")
        .unwrap();
    let before = snapshot(&vault);

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(
        recovery,
        Recovery {
            titles: Vec::new(),
            skipped: 4
        }
    );
    assert_eq!(snapshot(&vault), before);
    assert_eq!(titles(&vault), vec!["kept".to_owned()]);
}

#[test]
fn 読めない項目があっても_読める項目は戻る() {
    let vault = open_vault();
    let dropped = add_dropped(&vault, "dropped");
    let store = vault.backend();
    store
        .set(&entry_key("00000000000000a1"), "not json")
        .unwrap();
    store
        .set(&password_key("00000000000000a1"), "pw-2")
        .unwrap();

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(recovery.titles, vec!["dropped".to_owned()]);
    assert_eq!(recovery.skipped, 1);
    assert_eq!(listed_ids(&vault), vec![dropped.id]);
    assert_eq!(
        store.get(&entry_key("00000000000000a1")).unwrap(),
        "not json"
    );
}

#[test]
fn もう載っている項目は_2_度載せない() {
    let vault = open_vault();
    let kept = vault.add(draft("kept"), "pw-1", NOW).unwrap();
    let before = snapshot(&vault);

    let nothing = vault.recover_dropped(NOW).unwrap();

    assert_eq!(nothing, Recovery::default());
    assert_eq!(snapshot(&vault), before);

    let dropped = add_dropped(&vault, "dropped");
    let first = vault.recover_dropped(NOW).unwrap();
    let again = vault.recover_dropped(NOW).unwrap();

    assert_eq!(first.titles, vec!["dropped".to_owned()]);
    assert_eq!(again, Recovery::default());
    assert_eq!(listed_ids(&vault), vec![kept.id, dropped.id]);
}

#[test]
fn 並びの切れ目をまたいで戻す() {
    // 32 個でちょうど 1 件が埋まっている所へ、落ちた 2 つを戻す。
    let vault = open_vault();
    for number in 0..IDS_PER_CHUNK {
        vault
            .add(draft(&format!("site-{number}")), "pw-1", NOW)
            .unwrap();
    }
    let first = add_dropped(&vault, "over-1");
    let second = add_dropped(&vault, "over-2");
    let full_chunk = ids_in_chunk(&vault, 0);
    assert_eq!(full_chunk.len(), IDS_PER_CHUNK);

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(recovery.titles.len(), 2);
    assert_eq!(ids_in_chunk(&vault, 0), full_chunk);
    assert_eq!(
        sorted(ids_in_chunk(&vault, 1)),
        sorted(vec![first.id, second.id])
    );
    assert_eq!(titles(&vault).len(), IDS_PER_CHUNK + 2);
}

#[test]
fn 途中の件の空きへ詰めて戻す() {
    // 31 個の所へ 2 つ戻すと、1 つは 1 件目の空きへ、もう 1 つは 2 件目へ。
    let vault = open_vault();
    for number in 0..IDS_PER_CHUNK - 1 {
        vault
            .add(draft(&format!("site-{number}")), "pw-1", NOW)
            .unwrap();
    }
    add_dropped(&vault, "over-1");
    add_dropped(&vault, "over-2");

    vault.recover_dropped(NOW).unwrap();

    assert_eq!(ids_in_chunk(&vault, 0).len(), IDS_PER_CHUNK);
    assert_eq!(ids_in_chunk(&vault, 1).len(), 1);
}

#[test]
fn 並びに置けない形の_id_は戻さない() {
    // 長い id を並びへ足すと、1 件の長さを超えて、並びごと書けなくなる。
    let vault = open_vault();
    vault.add(draft("kept"), "pw-1", NOW).unwrap();
    let long_id = "a".repeat(64);
    let odd_id = "00\"00";
    for id in [long_id.as_str(), odd_id] {
        vault
            .backend()
            .set(&entry_key(id), &entry_json(id, "odd"))
            .unwrap();
        vault.backend().set(&password_key(id), "pw-2").unwrap();
    }
    let before = snapshot(&vault);

    let recovery = vault.recover_dropped(NOW).unwrap();

    assert_eq!(
        recovery,
        Recovery {
            titles: Vec::new(),
            skipped: 2
        }
    );
    assert_eq!(snapshot(&vault), before);
}

#[test]
fn 並びにあって項目の無い_id_も_消さない() {
    // 消している途中で止まった分。片づけるのは、消す側の仕事。
    let vault = open_vault();
    let kept = vault.add(draft("kept"), "pw-1", NOW).unwrap();
    let dropped = add_dropped(&vault, "dropped");
    vault.backend().delete(&entry_key(&kept.id)).unwrap();

    vault.recover_dropped(NOW).unwrap();

    assert_eq!(listed_ids(&vault), vec![kept.id, dropped.id]);
}

#[test]
fn 閉じていれば_探さない() {
    let mut vault = open_vault();
    let dropped = add_dropped(&vault, "dropped");
    vault.lock();
    let before = snapshot(&vault);

    let refused = vault.recover_dropped(NOW);

    assert!(matches!(refused, Err(VaultError::Locked)));
    assert_eq!(snapshot(&vault), before);
    assert!(!listed_ids(&vault).contains(&dropped.id));
}

#[test]
fn 目録が読めなければ_上から書かない() {
    let vault = open_vault();
    add_dropped(&vault, "dropped");
    vault.backend().set(INDEX_KEY, "{\"version\":99}").unwrap();
    let before = snapshot(&vault);

    let refused = vault.recover_dropped(NOW);

    assert!(matches!(refused, Err(VaultError::Broken { .. })));
    assert_eq!(snapshot(&vault), before);
}

/// 名前を並べる口の無い置き場所（macOS・Windows・Linux のほか）。
struct NoListing(MemoryBackend);

impl SecretBackend for NoListing {
    fn get(&self, key: &str) -> Result<String, SecretError> {
        self.0.get(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.0.set(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.delete(key)
    }

    fn names_with_prefix(&self, _prefix: &str) -> Result<Vec<String>, SecretError> {
        Err(SecretError::Unsupported)
    }
}

#[test]
fn 名前を並べられない置き場所では_そう断る() {
    let vault = open(NoListing(MemoryBackend::new()));
    vault.add(draft("kept"), "pw-1", NOW).unwrap();

    let refused = vault.recover_dropped(NOW);

    assert!(matches!(
        refused,
        Err(VaultError::Store(SecretError::Unsupported))
    ));
}
