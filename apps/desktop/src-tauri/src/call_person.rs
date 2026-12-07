//! **問いが出たら、OS の通知でも人を呼ぶ**（2026-12-07・別の席からの報告）。
//!
//! 窓の点滅（`nudge`）だけでは、人がホスト鍵の確認に約 30 分気づかず、
//! 時間で課金される機械の分を捨てました。点滅は Dock やタスクバーを見ていないと分かりません。
//! 通知なら、別の窓で作業していても画面の隅に出ます。
//!
//! 文は画面の言葉で出したいので、画面が起動時と言葉を変えたときに渡します
//! （`set_call_text`）。渡される前は、日英の両方で出します。
//! **接続先は載せません**（通知は OS の通知センターに残るため）。

use std::sync::Mutex;

/// 画面から渡される前の文。
const DEFAULT_TEXT: &str = "sshboard が確認を待っています / sshboard is waiting for your answer";

static TEXT: Mutex<Option<String>> = Mutex::new(None);

/// 通知に出す文。
pub fn text() -> String {
    TEXT.lock()
        .ok()
        .and_then(|held| held.clone())
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_TEXT.to_owned())
}

/// 画面の言葉の文を渡す。空なら既定に戻ります。
#[tauri::command]
pub fn set_call_text(text: String) {
    if let Ok(mut held) = TEXT.lock() {
        *held = Some(text);
    }
}

/// 通知を出す。**出せなくても止めません**（点滅は別に出ています）。
pub fn show(app: &tauri::AppHandle) {
    use tauri_plugin_notification::NotificationExt;
    if let Err(error) = app
        .notification()
        .builder()
        .title("sshboard")
        .body(text())
        .show()
    {
        eprintln!("[sshboard] 通知を出せません: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_follows_the_screen_language_and_falls_back_when_empty() {
        set_call_text(String::new());
        assert_eq!(text(), DEFAULT_TEXT);
        set_call_text("確認を待っています".into());
        assert_eq!(text(), "確認を待っています");
        set_call_text("  ".into());
        assert_eq!(text(), DEFAULT_TEXT);
    }
}
