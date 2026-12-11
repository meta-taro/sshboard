//! **点検表を画面へ**（D72）。人が書いた点検を並べ、［回す］で回し、最後の結果を見せます。
//!
//! 回す道は AI と同じ `Engine::run_check` です。**AI が回した結果も、ここで見えます**
//! （前回の値は点検 id × 接続ごとに実行体が持っています）。

use std::sync::Arc;

use sshboard_band::Actor;
use sshboard_engine::{CheckReport, Engine};
use sshboard_readonly::Check;
use tauri::{AppHandle, Emitter, State};

use crate::screen_failure::ScreenFailure;

/// 点検 1 つの見出しと手順の名前。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckLine {
    pub id: String,
    pub description: Option<String>,
    pub steps: Vec<String>,
    /// いまの宛先で最後に回した結果（人でも AI でも）。
    pub last: Option<CheckReport>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksOverview {
    /// 人が書くファイル。**絶対パスで言います**（探させない）。
    pub path: String,
    pub checks: Vec<CheckLine>,
}

#[tauri::command]
pub async fn checks_overview(
    engine: State<'_, Arc<Engine>>,
) -> Result<ChecksOverview, ScreenFailure> {
    let checks = engine.checks().map_err(ScreenFailure::from)?;
    let mut lines = Vec::with_capacity(checks.checks().len());
    for check in checks.checks() {
        lines.push(CheckLine {
            id: check.id.clone(),
            description: check.description.clone(),
            steps: check
                .steps
                .iter()
                .map(|step| step.title().to_owned())
                .collect(),
            last: engine.last_check(&check.id).await,
        });
    }
    Ok(ChecksOverview {
        path: engine.checks_path().display().to_string(),
        checks: lines,
    })
}

#[tauri::command]
pub async fn check_run(
    engine: State<'_, Arc<Engine>>,
    id: String,
) -> Result<CheckReport, ScreenFailure> {
    engine
        .run_check(Actor::Human, &id)
        .await
        .map_err(ScreenFailure::from)
}

/// **AI が出した点検の案**を画面へ渡すイベント（D72 の次の段）。
pub const CHECK_PROPOSAL_EVENT: &str = "check://proposal";

/// 案を画面へ押し出す。**案が人の目に触れないと、保存されないまま消えます。**
pub fn spawn_check_proposal_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_check_proposal();
        while watching.changed().await.is_ok() {
            let proposed: Option<Check> = watching.borrow().clone();
            if let Err(error) = app.emit(CHECK_PROPOSAL_EVENT, proposed) {
                eprintln!("[sshboard] 点検の案を画面へ渡せません: {error}");
            }
        }
    });
}

/// いま答えを待っている点検の案。**起動直後の取りこぼし対策。**
#[tauri::command]
pub fn check_proposal(engine: State<'_, Arc<Engine>>) -> Option<Check> {
    engine.check_proposal()
}

/// **人が案を保存する。**`checks.toml` へ書き足します。**この口は画面にしか在りません。**
///
/// **画面が見せていた案を受け取ります。**いま持っている案と違えば保存しません。
#[tauri::command]
pub fn check_proposal_save(
    engine: State<'_, Arc<Engine>>,
    shown: Check,
) -> Result<Check, ScreenFailure> {
    // **案が無い・差し替わった、は先にここで見る。**エンジンも同じ所で断りますが、
    // あちらの理由は文で届くので、画面が自分の言語で言えるようにします。
    if let Some(failure) = stale_proposal(engine.check_proposal().as_ref(), &shown) {
        return Err(failure);
    }
    // そのあとの値の断りは「足すと点検表が読めなくなる」です。どのファイルの話かを添えます。
    engine.save_check_proposal(&shown).map_err(|error| {
        ScreenFailure::from_check_save(error, engine.checks_path().display().to_string())
    })
}

/// 画面が見せていた案が、いま待っている案と同じか。**違えば、その理由。**
fn stale_proposal(waiting: Option<&Check>, shown: &Check) -> Option<ScreenFailure> {
    match waiting {
        None => Some(ScreenFailure::check_proposal_gone()),
        Some(check) if check != shown => Some(ScreenFailure::check_proposal_changed(&check.id)),
        Some(_) => None,
    }
}

/// **人が案を断る。**何も書きません。
#[tauri::command]
pub fn check_proposal_dismiss(engine: State<'_, Arc<Engine>>) {
    engine.dismiss_check_proposal();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(id: &str, description: &str) -> Check {
        Check {
            id: id.to_owned(),
            description: Some(description.to_owned()),
            steps: Vec::new(),
        }
    }

    #[test]
    fn 待っている案と同じなら_保存へ進める() {
        let waiting = check("disk", "空きを見る");

        assert_eq!(stale_proposal(Some(&waiting), &waiting.clone()), None);
    }

    #[test]
    fn 案がもう無ければ_そう伝える() {
        let gone = stale_proposal(None, &check("disk", "空きを見る"));

        assert_eq!(gone.map(|failure| failure.code), Some("checkProposalGone"));
    }

    #[test]
    fn 画面に出たあとで差し替わっていれば_いまの案の名前を添えて断る() {
        let waiting = check("disk", "空きと負荷を見る");

        let changed = stale_proposal(Some(&waiting), &check("disk", "空きを見る")).unwrap();

        assert_eq!(changed.code, "checkProposalChanged");
        assert_eq!(changed.id.as_deref(), Some("disk"));
    }
}
