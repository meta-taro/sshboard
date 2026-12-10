//! **項目の出し入れ**（一覧・足す・直す・消す・開く）。**どれも、解錠されているときだけ。**
//!
//! 入れ物（`Vault`）は、一覧だけなら解錠なしで返します。画面では、閉じているあいだは
//! 題もユーザー名も出さないので、ここで止めます。

use serde::{Deserialize, Serialize};
use sshboard_credentials::vault::{LoginChange, LoginDraft, LoginEntry, SecretBackend, Vault};
use tauri::State;

use super::failure::VaultFailure;
use super::{require_open, with_vault, VaultState};

/// 画面の欄（題・ユーザー名・URL・メモ）。**パスワードは別に渡します。**
#[derive(Debug, Clone, Deserialize)]
pub struct EntryInput {
    pub title: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub note: String,
}

/// 並びから落ちた項目を探した結果（画面へ返す形）。**パスワードは入っていません。**
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecoveredEntries {
    /// 一覧へ戻した項目の題。
    pub titles: Vec<String>,
    /// 並びに無いが、読めないので戻さなかった件数（触っていません）。
    pub skipped: usize,
}

/// 並びから落ちた項目を探して、一覧へ戻す。
pub(super) fn recover<B: SecretBackend>(
    vault: &mut Vault<B>,
    now: u64,
) -> Result<RecoveredEntries, VaultFailure> {
    let recovery = vault.recover_dropped(now)?;
    vault.keep_open(now);
    Ok(RecoveredEntries {
        titles: recovery.titles,
        skipped: recovery.skipped,
    })
}

/// 項目の一覧（パスワードなし）。
pub(super) fn list<B: SecretBackend>(
    vault: &mut Vault<B>,
    now: u64,
) -> Result<Vec<LoginEntry>, VaultFailure> {
    require_open(vault, now)?;
    let entries = vault.entries()?;
    vault.keep_open(now);
    Ok(entries)
}

/// 項目とパスワードを足す。
pub(super) fn add<B: SecretBackend>(
    vault: &mut Vault<B>,
    input: EntryInput,
    password: &str,
    now: u64,
) -> Result<LoginEntry, VaultFailure> {
    let draft = LoginDraft {
        title: input.title,
        username: input.username,
        url: input.url,
        note: input.note,
    };
    let entry = vault.add(draft, password, now)?;
    vault.keep_open(now);
    Ok(entry)
}

/// 項目を直す。**パスワードが空なら、前のまま。**
pub(super) fn update<B: SecretBackend>(
    vault: &mut Vault<B>,
    id: &str,
    input: EntryInput,
    new_password: Option<&str>,
    now: u64,
) -> Result<LoginEntry, VaultFailure> {
    let change = LoginChange {
        title: Some(input.title),
        username: Some(input.username),
        url: Some(input.url),
        note: Some(input.note),
    };
    let new_password = new_password.filter(|password| !password.is_empty());
    let entry = vault.update(id, change, new_password, now)?;
    vault.keep_open(now);
    Ok(entry)
}

/// 項目を消す（パスワードも）。
pub(super) fn remove<B: SecretBackend>(
    vault: &mut Vault<B>,
    id: &str,
    now: u64,
) -> Result<(), VaultFailure> {
    vault.remove(id, now)?;
    vault.keep_open(now);
    Ok(())
}

/// パスワードを開く（画面に出すため）。**ログやエラーへ写さないこと。**
pub(super) fn reveal<B: SecretBackend>(
    vault: &mut Vault<B>,
    id: &str,
    now: u64,
) -> Result<String, VaultFailure> {
    let revealed = vault.reveal(id, now)?;
    vault.keep_open(now);
    Ok(revealed.expose().to_owned())
}

/// 項目の一覧。**パスワードは入っていません。**
#[tauri::command]
pub async fn vault_entries(state: State<'_, VaultState>) -> Result<Vec<LoginEntry>, VaultFailure> {
    with_vault(&state, list).await
}

/// 項目を足す。
#[tauri::command]
pub async fn vault_add(
    entry: EntryInput,
    password: String,
    state: State<'_, VaultState>,
) -> Result<LoginEntry, VaultFailure> {
    with_vault(&state, move |vault, now| add(vault, entry, &password, now)).await
}

/// 項目を直す。`password` が無い・空なら、パスワードは前のまま。
#[tauri::command]
pub async fn vault_update(
    id: String,
    entry: EntryInput,
    password: Option<String>,
    state: State<'_, VaultState>,
) -> Result<LoginEntry, VaultFailure> {
    with_vault(&state, move |vault, now| {
        update(vault, &id, entry, password.as_deref(), now)
    })
    .await
}

/// 項目を消す。
#[tauri::command]
pub async fn vault_remove(id: String, state: State<'_, VaultState>) -> Result<(), VaultFailure> {
    with_vault(&state, move |vault, now| remove(vault, &id, now)).await
}

/// 並びから落ちた項目を探して、一覧へ戻す。**人が釦を押したときだけ呼ばれます。**
///
/// もう 1 つのアプリと同時に書いて一覧から消えた項目を、OS のストアから見つけます。
/// 足すだけで、何も消しません。
#[tauri::command]
pub async fn vault_recover_dropped(
    state: State<'_, VaultState>,
) -> Result<RecoveredEntries, VaultFailure> {
    with_vault(&state, recover).await
}

/// パスワードを画面に出す。**人が［表示］を押したときだけ呼ばれます。**
///
/// 画面は伏せ字で持ち、30 秒で隠します。写すだけなら、こちらではなく
/// `vault_copy_password` を使います（画面へ渡りません）。
#[tauri::command]
pub async fn vault_reveal(
    id: String,
    state: State<'_, VaultState>,
) -> Result<String, VaultFailure> {
    with_vault(&state, move |vault, now| reveal(vault, &id, now)).await
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{
        fresh_vault, open_vault, vault_with_biometric, NOW, SAMPLE_PASSWORD,
    };
    use super::*;

    fn input(title: &str) -> EntryInput {
        EntryInput {
            title: title.to_owned(),
            username: "demo-user".to_owned(),
            url: "https://example.invalid".to_owned(),
            note: "メモ".to_owned(),
        }
    }

    #[test]
    fn 足した項目が_一覧に出る_パスワードは出ない() {
        let mut vault = open_vault();

        let added = add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();
        let listed = list(&mut vault, NOW).unwrap();

        assert_eq!(listed, vec![added]);
        let sent = serde_json::to_string(&listed).unwrap();
        assert!(sent.contains("買い物"));
        assert!(!sent.contains(SAMPLE_PASSWORD));
    }

    #[test]
    fn 閉じているあいだは_一覧も出さない() {
        let mut vault = open_vault();
        add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();
        vault.lock();

        assert_eq!(list(&mut vault, NOW).unwrap_err().code, "locked");
        assert_eq!(
            add(&mut vault, input("別"), SAMPLE_PASSWORD, NOW)
                .unwrap_err()
                .code,
            "locked"
        );
    }

    #[test]
    fn 手段が選ばれていなければ_そう伝える() {
        let mut vault = fresh_vault();

        assert_eq!(list(&mut vault, NOW).unwrap_err().code, "noFactor");
    }

    #[test]
    fn 直すとき_パスワードが空なら_前のまま() {
        let mut vault = open_vault();
        let added = add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();

        let updated = update(&mut vault, &added.id, input("買い物 2"), Some(""), NOW).unwrap();

        assert_eq!(updated.title, "買い物 2");
        assert_eq!(reveal(&mut vault, &added.id, NOW).unwrap(), SAMPLE_PASSWORD);
    }

    #[test]
    fn 直すとき_パスワードを渡せば_置き換わる() {
        let mut vault = open_vault();
        let added = add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();

        update(
            &mut vault,
            &added.id,
            input("買い物"),
            Some("another-sample-not-real"),
            NOW,
        )
        .unwrap();

        assert_eq!(
            reveal(&mut vault, &added.id, NOW).unwrap(),
            "another-sample-not-real"
        );
    }

    #[test]
    fn 消すと_一覧からも_置き場所からも無くなる() {
        let mut vault = open_vault();
        let added = add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();

        remove(&mut vault, &added.id, NOW).unwrap();

        assert!(list(&mut vault, NOW).unwrap().is_empty());
        assert!(vault
            .backend()
            .get(&format!("password.{}", added.id))
            .is_err());
        assert_eq!(
            reveal(&mut vault, &added.id, NOW).unwrap_err().code,
            "notFound"
        );
    }

    #[test]
    fn 題が空なら_足さない() {
        let mut vault = open_vault();

        let refused = add(&mut vault, input("  "), SAMPLE_PASSWORD, NOW).unwrap_err();

        assert_eq!(refused.code, "invalid");
        assert!(list(&mut vault, NOW).unwrap().is_empty());
    }

    #[test]
    fn 使うたびに_閉じるまでの時間が延びる() {
        let mut vault = open_vault();

        list(&mut vault, NOW + 200).unwrap();

        // 解錠から 300 秒を過ぎても、最後に使ってから 300 秒までは開いている。
        assert!(vault.is_unlocked(NOW + 499));
        assert!(!vault.is_unlocked(NOW + 500));
    }

    #[test]
    fn 並びから落ちた項目を戻すと_一覧に出る() {
        let mut vault = open_vault();
        let added = add(&mut vault, input("買い物"), SAMPLE_PASSWORD, NOW).unwrap();
        // もう片方のアプリが、古い並び（空）で上書きした姿。
        vault
            .backend()
            .set("index.0", "{\"version\":2,\"ids\":[]}")
            .unwrap();
        assert!(list(&mut vault, NOW).unwrap().is_empty());

        let recovered = recover(&mut vault, NOW).unwrap();

        assert_eq!(
            serde_json::to_value(&recovered).unwrap(),
            serde_json::json!({ "titles": ["買い物"], "skipped": 0 })
        );
        assert_eq!(list(&mut vault, NOW).unwrap(), vec![added]);
    }

    #[test]
    fn 閉じた入れ物では_落ちた項目を探さない() {
        let mut vault = vault_with_biometric();

        assert_eq!(recover(&mut vault, NOW).unwrap_err().code, "locked");
    }

    #[test]
    fn 閉じた入れ物は_開くを断る() {
        let mut vault = vault_with_biometric();

        let refused = reveal(&mut vault, "0123456789abcdef", NOW).unwrap_err();

        assert_eq!(refused.code, "locked");
    }
}
