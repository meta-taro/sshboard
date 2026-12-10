//! **パスワードをクリップボードへ写す。**
//!
//! **パスワードは画面（WebView）へ渡しません。**ここで OS のクリップボードへ書き、
//! 30 秒たったら消します。そのあいだに人が別のものを写していたら、触りません
//! （人が写したものを消さないため）。

use std::time::Duration;

use sshboard_credentials::vault::{Revealed, SecretBackend, Vault};
use tauri::State;

use super::failure::VaultFailure;
use super::{with_vault, VaultState};

/// 写してから消すまでの長さ。
pub const CLEAR_AFTER: Duration = Duration::from_secs(30);

/// クリップボードの口（テストでは偽物に差し替えます）。
pub trait Clipboard {
    /// 文字を書く。
    fn write(&self, text: &str) -> Result<(), String>;
    /// いま入っている文字。文字でないもの・空なら `None`。
    fn read(&self) -> Result<Option<String>, String>;
    /// 空にする。
    fn clear(&self) -> Result<(), String>;
}

/// OS のクリップボード。
pub struct OsClipboard;

fn os_clipboard() -> Result<arboard::Clipboard, String> {
    arboard::Clipboard::new().map_err(|error| error.to_string())
}

impl Clipboard for OsClipboard {
    /// **OS の「クリップボードの履歴」には残しません**（Windows は履歴とクラウド同期、
    /// macOS は履歴を取る道具への目印）。目印を見ない道具は止められません。
    fn write(&self, text: &str) -> Result<(), String> {
        let mut clipboard = os_clipboard()?;
        let set = clipboard.set();
        #[cfg(windows)]
        let set = {
            use arboard::SetExtWindows;
            set.exclude_from_history().exclude_from_cloud()
        };
        #[cfg(target_os = "macos")]
        let set = {
            use arboard::SetExtApple;
            set.exclude_from_history()
        };
        set.text(text).map_err(|error| error.to_string())
    }

    fn read(&self) -> Result<Option<String>, String> {
        match os_clipboard()?.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn clear(&self) -> Result<(), String> {
        os_clipboard()?.clear().map_err(|error| error.to_string())
    }
}

/// パスワードをクリップボードへ写す。写したものを返します（あとで消すときに比べるため）。
pub(super) fn copy<B: SecretBackend>(
    vault: &mut Vault<B>,
    clipboard: &dyn Clipboard,
    id: &str,
    now: u64,
) -> Result<Revealed, VaultFailure> {
    let revealed = vault.reveal(id, now)?;
    clipboard
        .write(revealed.expose())
        .map_err(VaultFailure::clipboard)?;
    vault.keep_open(now);
    Ok(revealed)
}

/// **まだ同じものが入っていれば**、クリップボードを空にする。消したら `true`。
pub(super) fn clear_if_unchanged(clipboard: &dyn Clipboard, copied: &str) -> Result<bool, String> {
    if clipboard.read()?.as_deref() != Some(copied) {
        return Ok(false);
    }
    clipboard.clear()?;
    Ok(true)
}

/// パスワードをクリップボードへ写す。**画面へは渡しません。**消すまでの秒数を返します。
#[tauri::command]
pub async fn vault_copy_password(
    id: String,
    state: State<'_, VaultState>,
) -> Result<u64, VaultFailure> {
    let copied = with_vault(&state, move |vault, now| {
        copy(vault, &OsClipboard, &id, now)
    })
    .await?;
    std::thread::spawn(move || {
        std::thread::sleep(CLEAR_AFTER);
        if let Err(error) = clear_if_unchanged(&OsClipboard, copied.expose()) {
            // 30 秒後には、伝える相手の画面がもう無いことがあります。
            // 黙って捨てず、標準エラーへ残します（**パスワードは載せません**）。
            eprintln!("[sshboard] クリップボードを消せませんでした: {error}");
        }
    });
    Ok(CLEAR_AFTER.as_secs())
}

#[cfg(test)]
mod tests {
    use super::super::entries::{add, EntryInput};
    use super::super::test_support::{open_vault, FakeClipboard, NOW, SAMPLE_PASSWORD};
    use super::*;

    fn sample() -> EntryInput {
        EntryInput {
            title: "買い物".to_owned(),
            username: String::new(),
            url: String::new(),
            note: String::new(),
        }
    }

    #[test]
    fn 写すと_クリップボードに入る() {
        let mut vault = open_vault();
        let added = add(&mut vault, sample(), SAMPLE_PASSWORD, NOW).unwrap();
        let clipboard = FakeClipboard::default();

        copy(&mut vault, &clipboard, &added.id, NOW).unwrap();

        assert_eq!(clipboard.text().as_deref(), Some(SAMPLE_PASSWORD));
    }

    #[test]
    fn 閉じているあいだは_写さない() {
        let mut vault = open_vault();
        let added = add(&mut vault, sample(), SAMPLE_PASSWORD, NOW).unwrap();
        vault.lock();
        let clipboard = FakeClipboard::default();

        let refused = copy(&mut vault, &clipboard, &added.id, NOW).unwrap_err();

        assert_eq!(refused.code, "locked");
        assert_eq!(clipboard.text(), None);
    }

    #[test]
    fn 書けなかったら_そう伝える_パスワードは載せない() {
        let mut vault = open_vault();
        let added = add(&mut vault, sample(), SAMPLE_PASSWORD, NOW).unwrap();
        let clipboard = FakeClipboard::broken();

        let refused = copy(&mut vault, &clipboard, &added.id, NOW).unwrap_err();

        assert_eq!(refused.code, "clipboard");
        assert!(!format!("{refused:?}").contains(SAMPLE_PASSWORD));
    }

    #[test]
    fn 時間が来たら_まだ入っていれば消す() {
        let clipboard = FakeClipboard::default();
        clipboard.put(SAMPLE_PASSWORD);

        let cleared = clear_if_unchanged(&clipboard, SAMPLE_PASSWORD).unwrap();

        assert!(cleared);
        assert_eq!(clipboard.text(), None);
    }

    #[test]
    fn 人が別のものを写していたら_消さない() {
        let clipboard = FakeClipboard::default();
        clipboard.put("人が写した別の文");

        let cleared = clear_if_unchanged(&clipboard, SAMPLE_PASSWORD).unwrap();

        assert!(!cleared);
        assert_eq!(clipboard.text().as_deref(), Some("人が写した別の文"));
    }

    #[test]
    fn 消すまでの長さは_30_秒() {
        assert_eq!(CLEAR_AFTER.as_secs(), 30);
    }
}
