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

/// OS のクリップボードを開いて、`action` を行う。
#[cfg(not(target_os = "linux"))]
fn with_os_clipboard<T>(
    action: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<Result<T, arboard::Error>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    Ok(action(&mut clipboard))
}

/// OS のクリップボードを開いて、`action` を行う。
///
/// **Linux では、開いた口をアプリが終わるまで持ち続けます。**
/// X11 / Wayland のクリップボードは、中身を出し続けるのが書いた側の役目で、
/// 口を閉じると（クリップボードを預かる常駐の道具が無い環境では）中身も消えます。
/// 書くたびに開いて閉じると、「写した」と出たのに貼れない、が起きます。
#[cfg(target_os = "linux")]
fn with_os_clipboard<T>(
    action: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<Result<T, arboard::Error>, String> {
    static HELD: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    // 途中で落ちた誰かが持っていた口も、そのまま使えます（中に半端な状態を持ちません）。
    let mut held = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let clipboard = match held.as_mut() {
        Some(clipboard) => clipboard,
        None => held.insert(arboard::Clipboard::new().map_err(|error| error.to_string())?),
    };
    Ok(action(clipboard))
}

impl Clipboard for OsClipboard {
    /// **OS の「クリップボードの履歴」には残しません**（Windows は履歴とクラウド同期、
    /// macOS と Linux は履歴を取る道具への目印）。目印を見ない道具は止められません。
    fn write(&self, text: &str) -> Result<(), String> {
        with_os_clipboard(|clipboard| {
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
            #[cfg(target_os = "linux")]
            let set = {
                use arboard::SetExtLinux;
                set.exclude_from_history()
            };
            set.text(text)
        })?
        .map_err(|error| error.to_string())
    }

    fn read(&self) -> Result<Option<String>, String> {
        match with_os_clipboard(|clipboard| clipboard.get_text())? {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn clear(&self) -> Result<(), String> {
        with_os_clipboard(|clipboard| clipboard.clear())?.map_err(|error| error.to_string())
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

    /// **本物の OS のクリップボードを書き換えます。**人の手元では、写してあったものが消えるので、
    /// ふだんは走らせません。Linux の CI は、画面の無い X を立てて毎回走らせます ——
    /// Linux だけ、書いた口を持ち続ける別の道を通るためです（`with_os_clipboard`）。
    ///
    /// `cargo test -p sshboard-desktop --lib -- --ignored os_のクリップボード`
    #[test]
    #[ignore = "本物の OS のクリップボードを書き換える。Linux の CI が画面の無い X で走らせる"]
    fn os_のクリップボードへ書いたものを_書いた口を閉じたあとも読めて_消せる() {
        const PROBE: &str = "sshboard-clipboard-probe";
        let clipboard = OsClipboard;

        clipboard.write(PROBE).expect("書けない");
        // 書いた呼び出しは、もう返っています。それでも中身が残っていること。
        let read_back = clipboard.read().expect("読めない");
        let cleared = clear_if_unchanged(&clipboard, PROBE).expect("消せない");
        let after = clipboard.read().expect("消したあとに読めない");

        assert_eq!(read_back.as_deref(), Some(PROBE));
        assert!(cleared, "同じものが入っているのに、消さなかった");
        assert_ne!(
            after.as_deref(),
            Some(PROBE),
            "消したはずの文字が残っている"
        );
    }
}
