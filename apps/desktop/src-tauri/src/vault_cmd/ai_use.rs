//! **AI が保存したパスワードを使いたいと言ったときの、画面との橋。**
//!
//! AI は中身を読みません。実行体が、AI の握っている端末へ直接打ちます。
//! その前に、**使うたびに人が画面で確かめます**（題と、打つ先が出ます）。
//!
//! - 問いは実行体が持ち、ここは画面へ渡すだけ
//! - 答えられるのは、画面（人）だけ。AI の側に、同じ名前の道具はありません
//! - **問いが出ているあいだ、画面の撮影は伏せます**（解錠の欄が、同じ窓に出るため）

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sshboard_band::Actor;
use sshboard_credentials::vault::VaultError;
use sshboard_engine::{Engine, EngineError, LoginUseAsk};
use tauri::{AppHandle, Emitter, State};

use super::failure::VaultFailure;

/// 問いを画面へ渡すイベント。無くなったら `null` が流れます。
pub const SAVED_LOGIN_EVENT: &str = "saved-login://request";

/// **確かめの窓が、いま画面に出ているか。**出ているあいだ、撮影は伏せます。
static ASKING: AtomicBool = AtomicBool::new(false);

/// 撮影の口が見る。
pub fn asking() -> bool {
    ASKING.load(Ordering::SeqCst)
}

fn note_asking(asked: bool) {
    ASKING.store(asked, Ordering::SeqCst);
}

/// 実行体の断りを、画面へ渡す符丁へ。**閉じているときは、解錠の欄を出させます。**
fn failure_of(error: EngineError) -> VaultFailure {
    match error {
        EngineError::SavedLoginLocked => VaultFailure::from(VaultError::Locked),
        // **問いが入れ替わっていた。**画面は、いまの問いを取り直して描き直します。
        EngineError::SavedLoginAskChanged => VaultFailure::ask_changed(),
        other => VaultFailure::internal(other.to_string()),
    }
}

/// いま出ている問い（起動直後の取りこぼしを拾うため）。
#[tauri::command]
pub fn saved_login_request(engine: State<'_, Arc<Engine>>) -> Option<LoginUseAsk> {
    engine.login_use_request()
}

/// 人が答える。**答えられるのは人だけ。**
///
/// **`ask_id` は、人が読んだ窓の問いの番号**です。いま出ている問いの番号と違えば、
/// 何もせずに `askChanged` を返します（前の窓で押した答えを、あとの問いに効かせない）。
/// 「使う」と答えても、入れ物が閉じていれば通りません（`locked` が返り、問いは残ります）。
#[tauri::command]
pub async fn saved_login_answer(
    ask_id: u64,
    allow: bool,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), VaultFailure> {
    engine
        .answer_login_use(Actor::Human, ask_id, allow)
        .await
        .map_err(failure_of)
}

/// 問いが出た・消えたを、画面へ押し出す。
pub fn spawn_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_login_use_request();
        while watching.changed().await.is_ok() {
            let asked = watching.borrow().clone();
            note_asking(asked.is_some());
            if asked.is_some() {
                // **窓を見ていない人を呼ぶ。**気づかれない問いは、時間切れで下りるだけです。
                crate::session_cmd::nudge(&app);
            }
            if let Err(error) = app.emit(SAVED_LOGIN_EVENT, asked) {
                eprintln!("[sshboard] 保存したパスワードの問いを画面へ渡せません: {error}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 閉じているという断りは_解錠の欄を出す符丁になる() {
        assert_eq!(failure_of(EngineError::SavedLoginLocked).code, "locked");
    }

    #[test]
    fn 問いが入れ替わっていたという断りは_描き直させる符丁になる() {
        assert_eq!(
            failure_of(EngineError::SavedLoginAskChanged).code,
            "askChanged"
        );
    }

    #[test]
    fn そのほかの断りは_理由を付けて渡す() {
        let failure = failure_of(EngineError::SavedLoginRefused {
            reason: "繋がれていません".to_owned(),
        });

        assert_eq!(failure.code, "internal");
        assert!(failure
            .detail
            .is_some_and(|detail| detail.contains("繋がれていません")));
    }

    #[test]
    fn 窓が出ているあいだは_頼まれなくても伏せて撮る() {
        // **全体の印は、ここでは動かしません**（並んで走るほかの試験の撮影の判定を揺らすため）。
        assert!(
            crate::vault_cmd::covers_when(false, false, true),
            "確かめの窓が出ているのに、伏せずに撮れる"
        );
        assert!(
            !crate::vault_cmd::covers_when(false, false, false),
            "何も出ていないのに伏せている"
        );
    }

    #[test]
    fn 問いには_パスワードの欄が無い() {
        let ask = LoginUseAsk {
            ask_id: 7,
            title: "staging db".to_owned(),
            target: sshboard_engine::LoginTargetKind::Console,
            connection: "test-a".to_owned(),
            console: Some(3),
            operation: None,
            runs: None,
            submit: true,
            last_line: Some("Password:".to_owned()),
        };

        let sent = serde_json::to_value(&ask).expect("画面へ渡す形にできない");

        assert_eq!(
            sent,
            serde_json::json!({
                "askId": 7,
                "title": "staging db",
                "target": "console",
                "connection": "test-a",
                "console": 3,
                "operation": null,
                "runs": null,
                "submit": true,
                "lastLine": "Password:",
            })
        );
    }
}
