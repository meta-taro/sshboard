//! OS のストアへの置き方（名前・JSON の形・1 件の長さ）。
//!
//! **Windows の資格情報マネージャーは 1 件 2560 バイトまで**なので、
//! 項目は 1 件ずつ、id の並びは 32 個ずつに分けて置きます。
//! テストの置き場所には同じ上限を付けてあるので、超える書き込みを作れば落ちます。

use super::index::{chunk_key, entry_key, password_key};
use super::test_support::{draft, open_vault, NOW};
use super::*;

fn json_at(vault: &Vault<MemoryBackend>, key: &str) -> serde_json::Value {
    serde_json::from_str(&vault.backend().get(key).unwrap()).unwrap()
}

fn chunk_count(vault: &Vault<MemoryBackend>) -> u64 {
    json_at(vault, INDEX_KEY)["chunks"].as_u64().unwrap()
}

fn ids_in_chunk(vault: &Vault<MemoryBackend>, number: usize) -> Vec<String> {
    json_at(vault, &chunk_key(number))["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect()
}

fn index_item_names(vault: &Vault<MemoryBackend>) -> Vec<String> {
    vault
        .backend()
        .keys()
        .into_iter()
        .filter(|key| key.starts_with(INDEX_CHUNK_KEY_PREFIX))
        .collect()
}

fn add_many(vault: &Vault<MemoryBackend>, count: usize) -> Vec<LoginEntry> {
    (0..count)
        .map(|number| {
            vault
                .add(draft(&format!("site-{number}")), "pw-1", NOW)
                .unwrap()
        })
        .collect()
}

fn ids_of(entries: &[LoginEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.id.clone()).collect()
}

// ── 形 ────────────────────────────────────────────────

#[test]
fn 置く名前と_json_の形() {
    let vault = open_vault();

    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();

    assert_eq!(
        vault.backend().keys(),
        vec![
            entry_key(&added.id),
            "index".to_owned(),
            "index.0".to_owned(),
            password_key(&added.id),
            "unlock-settings".to_owned(),
        ]
    );
    assert_eq!(entry_key(&added.id), format!("entry.{}", added.id));
    assert_eq!(password_key(&added.id), format!("password.{}", added.id));
    assert_eq!(
        json_at(&vault, &entry_key(&added.id)),
        serde_json::json!({
            "version": 1,
            "id": added.id,
            "title": "mail",
            "username": "user-of-mail",
            "url": "https://mail.example",
            "note": "",
        })
    );
    assert_eq!(
        json_at(&vault, "index"),
        serde_json::json!({ "version": 2, "chunks": 1 })
    );
    assert_eq!(
        json_at(&vault, "index.0"),
        serde_json::json!({ "version": 2, "ids": [added.id] })
    );
}

// ── 分けて置く ────────────────────────────────────────

#[test]
fn 百件入れても_1_件の上限を超えず_順番どおりに読める() {
    let vault = open_vault();

    let added = add_many(&vault, 100);

    assert_eq!(vault.entries().unwrap(), added);
    assert_eq!(vault.titles().unwrap().len(), 100);
    assert_eq!(vault.titles().unwrap()[99], "site-99");
    assert_eq!(chunk_count(&vault), 4);
    assert_eq!(ids_in_chunk(&vault, 0).len(), IDS_PER_CHUNK);
    assert_eq!(ids_in_chunk(&vault, 3).len(), 100 - 3 * IDS_PER_CHUNK);
    for key in vault.backend().keys() {
        let units = vault.backend().get(&key).unwrap().encode_utf16().count();
        assert!(units <= MAX_ITEM_UTF16_UNITS, "{key} が {units} 単位ある");
    }
}

#[test]
fn id_の並びは_32_個で次の_1_件へ移る() {
    let vault = open_vault();

    add_many(&vault, IDS_PER_CHUNK);
    assert_eq!(chunk_count(&vault), 1);

    let next = vault.add(draft("one-more"), "pw-1", NOW).unwrap();
    assert_eq!(chunk_count(&vault), 2);
    assert_eq!(ids_in_chunk(&vault, 1), vec![next.id]);
}

#[test]
fn 途中を消すと_並びを詰める() {
    let vault = open_vault();
    let added = add_many(&vault, 100);

    vault.remove(&added[5].id, NOW).unwrap();

    let expected: Vec<LoginEntry> = added
        .iter()
        .filter(|entry| entry.id != added[5].id)
        .cloned()
        .collect();
    assert_eq!(vault.entries().unwrap(), expected);
    assert_eq!(chunk_count(&vault), 4);
    assert_eq!(ids_in_chunk(&vault, 0), ids_of(&expected[..IDS_PER_CHUNK]));
    assert_eq!(ids_in_chunk(&vault, 3).len(), 99 - 3 * IDS_PER_CHUNK);
}

#[test]
fn 並びが減ったら_余った_1_件を残さない() {
    let vault = open_vault();
    let added = add_many(&vault, 2 * IDS_PER_CHUNK + 1);
    assert_eq!(chunk_count(&vault), 3);

    vault.remove(&added[0].id, NOW).unwrap();

    assert_eq!(chunk_count(&vault), 2);
    assert_eq!(
        index_item_names(&vault),
        vec!["index.0".to_owned(), "index.1".to_owned()]
    );
    assert_eq!(vault.entries().unwrap().len(), 2 * IDS_PER_CHUNK);
}

#[test]
fn 全部消すと_並びも項目もパスワードも残らない() {
    let vault = open_vault();
    let added = add_many(&vault, IDS_PER_CHUNK + 1);

    for entry in &added {
        vault.remove(&entry.id, NOW).unwrap();
    }

    assert!(vault.entries().unwrap().is_empty());
    assert_eq!(chunk_count(&vault), 0);
    assert_eq!(
        vault.backend().keys(),
        vec!["index".to_owned(), "unlock-settings".to_owned()]
    );
}

#[test]
fn 直しても_並びは書き換えない() {
    let vault = open_vault();
    let added = add_many(&vault, 3);
    let before = vault.backend().get("index.0").unwrap();
    let change = LoginChange {
        title: Some("renamed".to_owned()),
        ..LoginChange::default()
    };

    vault.update(&added[1].id, change, None, NOW).unwrap();

    assert_eq!(vault.backend().get("index.0").unwrap(), before);
    assert_eq!(vault.titles().unwrap()[1], "renamed");
}

// ── 1 件の長さ ────────────────────────────────────────

#[test]
fn 長すぎる項目は_はっきり断って_何も置かない() {
    let vault = open_vault();
    let before = vault.backend().keys();
    let too_long = LoginDraft {
        note: "a".repeat(MAX_ITEM_UTF16_UNITS),
        ..draft("mail")
    };

    let error = vault.add(too_long, "pw-1", NOW).unwrap_err();

    assert!(matches!(
        error,
        VaultError::TooLarge {
            limit: MAX_ITEM_UTF16_UNITS,
            ..
        }
    ));
    assert!(error.to_string().contains("1200"));
    assert_eq!(vault.backend().keys(), before);
}

#[test]
fn 長すぎるパスワードは_はっきり断って_何も置かない() {
    let vault = open_vault();
    let before = vault.backend().keys();
    let too_long = "p".repeat(MAX_ITEM_UTF16_UNITS + 1);

    let error = vault.add(draft("mail"), &too_long, NOW).unwrap_err();

    assert!(matches!(error, VaultError::TooLarge { .. }));
    assert!(!format!("{error} {error:?}").contains("ppp"));
    assert_eq!(vault.backend().keys(), before);
}

#[test]
fn 上限ちょうどのパスワードは置ける() {
    let mut vault = open_vault();
    let longest = "p".repeat(MAX_ITEM_UTF16_UNITS);

    let added = vault.add(draft("mail"), &longest, NOW).unwrap();

    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), longest);
}

#[test]
fn 長さは_utf16_の単位で数える() {
    let vault = open_vault();
    // 絵文字 1 つは 2 単位。601 個で上限を超える。
    let too_long = "😀".repeat(MAX_ITEM_UTF16_UNITS / 2 + 1);

    assert!(matches!(
        vault.add(draft("mail"), &too_long, NOW),
        Err(VaultError::TooLarge { .. })
    ));
}

#[test]
fn 直して長すぎるようになるなら_断って_前のままにする() {
    let mut vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let too_long_note = LoginChange {
        note: Some("a".repeat(MAX_ITEM_UTF16_UNITS)),
        ..LoginChange::default()
    };
    let too_long_password = "p".repeat(MAX_ITEM_UTF16_UNITS + 1);

    assert!(matches!(
        vault.update(&added.id, too_long_note, Some("pw-2"), NOW),
        Err(VaultError::TooLarge { .. })
    ));
    assert!(matches!(
        vault.update(
            &added.id,
            LoginChange::default(),
            Some(&too_long_password),
            NOW
        ),
        Err(VaultError::TooLarge { .. })
    ));

    assert_eq!(vault.entries().unwrap(), vec![added.clone()]);
    assert_eq!(vault.reveal(&added.id, NOW).unwrap().expose(), "pw-1");
}

// ── 途中で失敗したとき ────────────────────────────────

#[test]
fn 並びに書けなかったら_項目もパスワードも残さない() {
    let vault = open_vault();
    let before = vault.backend().keys();
    vault.backend().break_writes("index.0");

    let result = vault.add(draft("mail"), "pw-1", NOW);

    assert!(matches!(result, Err(VaultError::Store(_))));
    assert_eq!(vault.backend().keys(), before);
}

#[test]
fn 項目を消せなかったら_一覧に残す() {
    let vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.backend().break_deletes(&entry_key(&added.id));

    let result = vault.remove(&added.id, NOW);

    assert!(matches!(result, Err(VaultError::Store(_))));
    // パスワードは消えたが、項目は一覧に残っているので、もう一度消せる。
    assert_eq!(vault.entries().unwrap(), vec![added]);
}

#[test]
fn 並びを詰められなかったら_消えた項目は一覧に出さず_もう一度消せる() {
    let vault = open_vault();
    let kept = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    let removed = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault.backend().break_writes("index.0");

    let result = vault.remove(&removed.id, NOW);

    assert!(matches!(result, Err(VaultError::Store(_))));
    // 項目とパスワードはもう無い。並びに id だけが残っている。
    let keys = vault.backend().keys();
    assert!(!keys.contains(&entry_key(&removed.id)));
    assert!(!keys.contains(&password_key(&removed.id)));
    assert_eq!(vault.entries().unwrap(), vec![kept]);
    assert_eq!(vault.titles().unwrap(), vec!["bank".to_owned()]);
    // id が並びに残っているあいだは「無い」と返さない（書けるようになれば片づく）。
    assert!(matches!(
        vault.remove(&removed.id, NOW),
        Err(VaultError::Store(_))
    ));
}

// ── 読めない形 ────────────────────────────────────────

#[test]
fn 目録の根が壊れていたら_中身を載せずに断る() {
    let vault = open_vault();
    vault
        .backend()
        .set(INDEX_KEY, "{ pw-1 こわれている")
        .unwrap();

    let error = vault.entries().unwrap_err();

    assert!(matches!(error, VaultError::Broken { .. }));
    assert!(!format!("{error} {error:?}").contains("pw-1"));
    assert!(matches!(vault.titles(), Err(VaultError::Broken { .. })));
    // **読めない目録の上に書き足して、前の項目を失わせない。**
    assert!(matches!(
        vault.add(draft("mail"), "pw-2", NOW),
        Err(VaultError::Broken { .. })
    ));
}

#[test]
fn 知らない版の目録は読まない() {
    let vault = open_vault();
    vault
        .backend()
        .set(INDEX_KEY, r#"{"version":1,"entries":[]}"#)
        .unwrap();

    assert!(matches!(vault.entries(), Err(VaultError::Broken { .. })));

    vault
        .backend()
        .set(INDEX_KEY, r#"{"version":3,"chunks":0}"#)
        .unwrap();

    assert!(matches!(vault.entries(), Err(VaultError::Broken { .. })));
}

#[test]
fn 並びの_1_件が欠けていたら_少ない一覧を返さずに断る() {
    let vault = open_vault();
    add_many(&vault, IDS_PER_CHUNK + 1);
    vault.backend().delete("index.1").unwrap();

    assert!(matches!(vault.entries(), Err(VaultError::Broken { .. })));
    assert!(matches!(vault.titles(), Err(VaultError::Broken { .. })));
}

#[test]
fn 項目の中身が壊れていたら_中身を載せずに断る() {
    let vault = open_vault();
    let added = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    vault
        .backend()
        .set(&entry_key(&added.id), "{ pw-1 こわれている")
        .unwrap();

    let error = vault.entries().unwrap_err();

    assert!(matches!(error, VaultError::Broken { .. }));
    assert!(!format!("{error} {error:?}").contains("pw-1"));
    assert!(matches!(vault.titles(), Err(VaultError::Broken { .. })));
}

#[test]
fn 項目の_id_が名前と食い違っていたら断る() {
    let vault = open_vault();
    let first = vault.add(draft("mail"), "pw-1", NOW).unwrap();
    let second = vault.add(draft("bank"), "pw-2", NOW).unwrap();
    let swapped = vault.backend().get(&entry_key(&second.id)).unwrap();
    vault
        .backend()
        .set(&entry_key(&first.id), &swapped)
        .unwrap();

    assert!(matches!(vault.entries(), Err(VaultError::Broken { .. })));
}
