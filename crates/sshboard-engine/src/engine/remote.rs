//! **出先の許可（6 桁）**（2026-12-04・オーナーの決定）。
//!
//! 人が画面の前に居ないと、許可の問いは誰にも押されず、作業がそこで止まりました。
//! 出先の人は Claude Code のリモート（RC）でエージェントと話しています。
//! **RC の会話はエージェントが全部読めて、自分で打ち返せる**ので、
//! 「許可」や合言葉を会話に出しても、押したのが人だとは言えません。
//!
//! そこで**スマホの認証アプリの 6 桁**を使います。種は机の前で一度だけ登録し、
//! エージェントは持ちません。**打ち返された 6 桁が合うことが、人が答えた証明**です。
//!
//! 「押した時点で人が居た」を**溜まらないこと**で作る立場は変えません ——
//! 6 桁は 30 秒で変わり、1 度使えば通らず、**問いが出ていないときは何も許可しません。**
//!
//! **出先から許可できるのは、人が `operations.toml` に `remote = true` と書いた操作だけ**です。
//! パスワードの要る操作は、打つ場所が画面にしか無いので、出先からは許可しません。

use sshboard_credentials::{OneTimeKey, Verdict};
use sshboard_diag::Stage;
use tokio::time::Instant;

use super::{Approval, Engine};
use crate::error::EngineError;

/// **続けて違ってよい回数。**ここで止め、画面の前で登録し直すまで使えません。
///
/// 6 桁は 100 万通りで、1 回に当たる見込みは前後のずれを入れても 3/1,000,000。
/// 5 回で止めれば、総当たりで通る見込みは無視できる大きさに収まります。
const WRONG_LIMIT: u32 = 5;

/// 出先の許可の状態。**種は外へ出しません。**
#[derive(Default)]
pub(crate) struct RemoteGate {
    key: Option<OneTimeKey>,
    /// 前に通した区切り。**これ以前の数字は通しません**（使い回させない）。
    last_step: Option<u64>,
    /// 続けて違った回数。通れば 0 に戻ります。
    wrong: u32,
}

impl Engine {
    /// 出先の許可の種を置く（`None` で外す）。**画面（人）だけが呼びます。**
    ///
    /// 置き直すと、使った数字の記録と、違った回数も戻ります（止まっていたら解けます）。
    pub async fn set_remote_key(&self, key: Option<OneTimeKey>) {
        *self.remote.lock().await = RemoteGate {
            key,
            ..RemoteGate::default()
        };
    }

    /// 出先の許可が登録されているか。**種そのものは返しません。**
    pub async fn remote_key_registered(&self) -> bool {
        self.remote.lock().await.key.is_some()
    }

    /// **人が打ち返した 6 桁で、いま画面に出ている問いを許可する。**
    ///
    /// 通ったら、許可した操作の id を返します。待っていた `run_operation` は、
    /// そのまま進みます（呼び直す必要はありません）。
    ///
    /// # Errors
    ///
    /// 通さなかったときは [`EngineError::RemoteApprovalRefused`]。**画面の問いは残します。**
    pub async fn approve_with_code(
        &self,
        typed: &str,
        unix_secs: u64,
    ) -> Result<String, EngineError> {
        let mut gate = self.remote.lock().await;
        let Some(key) = gate.key.clone() else {
            return Err(refused(
                "出先の許可が登録されていません。机の前で、画面の［出先の許可］からスマホを登録してください",
            ));
        };
        if gate.wrong >= WRONG_LIMIT {
            return Err(refused(
                "6 桁が続けて違ったので、出先の許可を止めています。画面の前で登録し直すまで使えません",
            ));
        }
        let Some(asked) = self.operation_request.borrow().clone() else {
            // **先回りの許可を溜めない。**
            return Err(refused("いま許可を待っている操作がありません"));
        };
        let remote_ok = self
            .operations()?
            .get(&asked.id)
            .is_some_and(|operation| operation.remote);
        if !remote_ok {
            return Err(refused(&format!(
                "{} は出先から許可できません（operations.toml のその操作に remote = true が書かれていません。書けるのは人だけです）",
                asked.id
            )));
        }
        if asked.needs_secret {
            return Err(refused(
                "この操作はパスワードが要ります。パスワードを打つ場所は画面にしか無いので、出先からは許可できません",
            ));
        }

        match key.check(typed, unix_secs, gate.last_step) {
            Verdict::Accepted { step } => {
                gate.last_step = Some(step);
                gate.wrong = 0;
            }
            Verdict::AlreadyUsed => {
                return Err(refused(
                    "その 6 桁はもう使われました。認証アプリの数字が変わるのを待って、新しい 6 桁をもらってください",
                ));
            }
            Verdict::Wrong => {
                gate.wrong += 1;
                let left = WRONG_LIMIT - gate.wrong;
                self.diag.warn(
                    Stage::Exec,
                    Some(&asked.connection),
                    format!(
                        "出先の 6 桁が合いませんでした（{} の許可・あと {left} 回）",
                        asked.id
                    ),
                );
                return Err(refused(&format!(
                    "6 桁が合いません（あと {left} 回で出先の許可が止まります）"
                )));
            }
        }
        drop(gate);

        // **ここからは画面で［許可］を押したのと同じ**（札を 1 枚置き、問いを下ろす）。
        self.operation_request.send_replace(None);
        self.operation_approvals.lock().await.push(Approval {
            id: asked.id.clone(),
            connection: asked.connection.clone(),
            runs: asked.runs,
            at: Instant::now(),
            secret: None,
        });
        self.diag.info(
            Stage::Exec,
            Some(&asked.connection),
            format!("人が出先から 6 桁で {} を許可しました", asked.id),
        );
        Ok(asked.id)
    }
}

fn refused(reason: &str) -> EngineError {
    EngineError::RemoteApprovalRefused {
        reason: reason.to_owned(),
    }
}
