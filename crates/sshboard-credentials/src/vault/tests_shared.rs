//! **2 つのアプリが、同じ場所を読み書きする。**
//!
//! OS のストアには、いくつもの件をまとめて書き換える口がありません。
//! だから、書いている途中の姿がもう片方から見えます。
//!
//! - 項目は 1 件ずつなので、同じ項目を両方が直したら、あとから書いた方が残ります。
//! - id の並びは、**書く直前に読み直し**、自分の id だけを足す・外す。
//! - 並びに id があるのに項目が無い・項目はあるのに並びに id が無いものは、
//!   書いている途中として**飛ばします**（次に書く側が片づけます）。

use std::cell::Cell;

use super::index::{chunk_key, entry_key, password_key};
use super::test_support::{draft, open, open_vault, NOW, WINDOWS_ITEM_UTF16_UNITS};
use super::*;
use crate::SecretError;

/// もう片方のアプリが足す項目の id（偽物）。
const OTHER_ID: &str = "00000000000000aa";

fn ids_in_first_chunk(store: &MemoryBackend) -> Vec<String> {
    let Ok(text) = store.get(&chunk_key(0)) else {
        return Vec::new();
    };
    let chunk: serde_json::Value = serde_json::from_str(&text).unwrap();
    chunk["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect()
}

fn write_first_chunk(store: &MemoryBackend, ids: &[String]) {
    let chunk = serde_json::json!({ "version": 2, "ids": ids });
    let root = serde_json::json!({ "version": 2, "chunks": 1 });
    store.set(&chunk_key(0), &chunk.to_string()).unwrap();
    store.set(INDEX_KEY, &root.to_string()).unwrap();
}

/// もう片方のアプリが、項目を 1 つ足す（パスワード → 項目 → id の並び）。
fn other_app_adds(store: &MemoryBackend) {
    let entry = serde_json::json!({
        "version": 1,
        "id": OTHER_ID,
        "title": "from-other-app",
        "username": "",
        "url": "",
        "note": "",
    });
    store.set(&password_key(OTHER_ID), "pw-9").unwrap();
    store.set(&entry_key(OTHER_ID), &entry.to_string()).unwrap();
    let ids: Vec<String> = ids_in_first_chunk(store)
        .into_iter()
        .chain(std::iter::once(OTHER_ID.to_owned()))
        .collect();
    write_first_chunk(store, &ids);
}

/// **こちらが項目を書いた・消した瞬間に、もう片方のアプリが割り込んで 1 つ足す**置き場所。
///
/// こちらが並びを読んでから書くまでのあいだに、並びが変わる場面を作ります。
struct Racing {
    store: MemoryBackend,
    has_raced: Cell<bool>,
}

impl Racing {
    fn new() -> Self {
        Self {
            store: MemoryBackend::with_item_limit(WINDOWS_ITEM_UTF16_UNITS),
            has_raced: Cell::new(false),
        }
    }

    fn race_once(&self, key: &str) {
        let is_our_entry = key.starts_with(ENTRY_KEY_PREFIX) && key != entry_key(OTHER_ID);
        if is_our_entry && !self.has_raced.replace(true) {
            other_app_adds(&self.store);
        }
    }
}

impl SecretBackend for Racing {
    fn get(&self, key: &str) -> Result<String, SecretError> {
        self.store.get(key)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.store.set(key, value)?;
        self.race_once(key);
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.store.delete(key)?;
        self.race_once(key);
        Ok(())
    }

    fn names_with_prefix(&self, prefix: &str) -> Result<Vec<String>, SecretError> {
        self.store.names_with_prefix(prefix)
    }
}

#[test]
fn 区分名に_製品の名前を入れない() {
    assert_eq!(LOGINS_SERVICE, "shared-logins");
}

// ── 並びは、書く直前に読み直す ────────────────────────

#[test]
fn 足している最中に_もう片方が足した項目を_並びから落とさない() {
    let vault = open(Racing::new());

    let ours = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    assert_eq!(
        ids_in_first_chunk(&vault.backend().store),
        vec![OTHER_ID.to_owned(), ours.id]
    );
    assert_eq!(
        vault.titles().unwrap(),
        vec!["from-other-app".to_owned(), "mail".to_owned()]
    );
}

#[test]
fn 消している最中に_もう片方が足した項目を_並びから落とさない() {
    let racing = Racing::new();
    racing.has_raced.set(true);
    let vault = open(racing);
    let kept = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    let removed = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.backend().has_raced.set(false);

    vault.remove(&removed.id, NOW).unwrap();

    assert_eq!(
        ids_in_first_chunk(&vault.backend().store),
        vec![kept.id, OTHER_ID.to_owned()]
    );
}

// ── 並びに id があるのに、項目が無い ──────────────────

#[test]
fn 項目の無い_id_は飛ばし_次に書くときに並びから外す() {
    let vault = open_vault();
    let first = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let half_removed = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    // もう片方のアプリが、消している途中（パスワードと項目は消えた・並びはまだ）。
    vault
        .backend()
        .delete(&password_key(&half_removed.id))
        .unwrap();
    vault
        .backend()
        .delete(&entry_key(&half_removed.id))
        .unwrap();

    assert_eq!(vault.entries().unwrap(), vec![first.clone()]);
    assert_eq!(vault.titles().unwrap(), vec!["mail".to_owned()]);

    let third = vault.add(draft("shop"), "pw-3", NOW).unwrap();

    assert_eq!(
        ids_in_first_chunk(vault.backend()),
        vec![first.id, third.id]
    );
}

#[test]
fn 項目の無い_id_は_消し直せば片づく() {
    let vault = open_vault();
    let first = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let half_removed = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    vault
        .backend()
        .delete(&entry_key(&half_removed.id))
        .unwrap();

    vault.remove(&half_removed.id, NOW).unwrap();

    assert_eq!(ids_in_first_chunk(vault.backend()), vec![first.id]);
    assert!(!vault
        .backend()
        .keys()
        .contains(&password_key(&half_removed.id)));
}

// ── 項目はあるのに、並びに id が無い ──────────────────

/// 項目とパスワードは置かれたが、並びにまだ id が無い（足している途中）入れ物。
fn vault_with_half_added() -> (Vault<MemoryBackend>, LoginEntry, LoginEntry) {
    let vault = open_vault();
    let listed = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let half_added = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    write_first_chunk(vault.backend(), std::slice::from_ref(&listed.id));
    (vault, listed, half_added)
}

#[test]
fn 並びに無い項目は_書いている途中として飛ばす() {
    let (mut vault, listed, half_added) = vault_with_half_added();

    assert_eq!(vault.entries().unwrap(), vec![listed]);
    assert_eq!(vault.titles().unwrap(), vec!["mail".to_owned()]);
    assert!(matches!(
        vault.update(&half_added.id, LoginChange::default(), Some("pw-3"), NOW),
        Err(VaultError::NotFound { .. })
    ));
    assert!(matches!(
        vault.reveal(&half_added.id, NOW),
        Err(VaultError::NotFound { .. })
    ));
    // 断っただけで、もう片方が書いている途中のものには触らない。
    assert_eq!(
        vault.backend().get(&password_key(&half_added.id)).unwrap(),
        "pw-2"
    );
}

#[test]
fn 並びに無い項目は_消せば_項目もパスワードも片づく() {
    let (vault, listed, half_added) = vault_with_half_added();

    vault.remove(&half_added.id, NOW).unwrap();

    let keys = vault.backend().keys();
    assert!(!keys.contains(&entry_key(&half_added.id)));
    assert!(!keys.contains(&password_key(&half_added.id)));
    assert_eq!(vault.entries().unwrap(), vec![listed]);
}
