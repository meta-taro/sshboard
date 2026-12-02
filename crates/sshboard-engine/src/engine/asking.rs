//! **尋ねたら、人が押すまでその場で待つ**（2026-12-02・オーナーの指摘）。
//!
//! それまでの頼む口（`run_operation` / `console_open`）は、人に尋ねた瞬間に
//! 「尋ねています」で返していました。AI はそこでターンを閉じ、
//! **人が［許可］を押しても気づかずに止まったまま**でした ——
//! 「許可してください」と言って待つだけの AI を、人が毎回声をかけて起こしていました。
//!
//! 待つ口（`await_answer`）も、押し出し（channels）も在りましたが、
//! どちらも **AI が自分から呼ぶか、特別な立ち上げ方をしたときだけ**効きます。
//! 頼む口そのものが待てば、AI の心がけに頼りません。
//!
//! - **押されたら、呼び直さずにそのまま進む**
//! - **断られたら「断られた」と返す。もう一度は尋ねない**（人に同じ問いを何度も出さない）
//! - **時間内に答えが無ければ、問いを残したまま返す**（黙って固まらない。人はあとからでも押せる）

use std::future::Future;

use sshboard_band::Actor;
use sshboard_ssh::Ran;
use tokio::time::Duration;

use super::{Engine, OperationAsk, StandingAllowance, APPROVAL_LIVES_FOR};
use crate::error::EngineError;

impl Engine {
    /// 操作を走らせる。**尋ねることになったら、人が答えるまで `how_long` まで待つ。**
    ///
    /// # Errors
    ///
    /// - 人が断った（または問いが消えた）: [`EngineError::OperationRefused`]
    /// - 時間内に答えが無い: 最初の [`EngineError::OperationApprovalNeeded`]（問いは残る）
    /// - それ以外は `run_operation_with` と同じ
    pub async fn run_operation_asking(
        &self,
        actor: Actor,
        id: &str,
        file: Option<&str>,
        how_long: Duration,
    ) -> Result<Ran, EngineError> {
        let first = self.run_operation_with(actor, id, file).await;
        let Err(EngineError::OperationApprovalNeeded { connection, .. }) = &first else {
            return first;
        };
        let on = connection.clone();
        if !self.operation_question_gone(id, &on, how_long).await {
            return first;
        }
        if self.operation_allowed(id, &on).await {
            // **呼び直さずに進む。**許可の札は、この 2 回目で使われます。
            return self.run_operation_with(actor, id, file).await;
        }
        Err(EngineError::OperationRefused { id: id.to_owned() })
    }

    /// 端末を取りに行く（`attempt`）。**尋ねることになったら、人が答えるまで待つ。**
    ///
    /// 尋ねるのは AI のときだけなので、答えの読み取りも AI の側で見ます。
    ///
    /// # Errors
    ///
    /// - 人が渡さなかった（または問いが消えた）: [`EngineError::ConsoleRefused`]
    /// - 時間内に答えが無い: 最初の [`EngineError::ConsoleApprovalNeeded`]（問いは残る）
    /// - それ以外は `attempt` の返したもの
    pub async fn console_asking<T, F, Fut>(
        &self,
        how_long: Duration,
        attempt: F,
    ) -> Result<T, EngineError>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<T, EngineError>>,
    {
        let first = attempt().await;
        if !matches!(first, Err(EngineError::ConsoleApprovalNeeded)) {
            return first;
        }
        if !self.console_question_gone(how_long).await {
            return first;
        }
        if self.console_may_open(Actor::Ai).await.is_some() {
            return attempt().await;
        }
        Err(EngineError::ConsoleRefused)
    }

    /// **その操作の問いが画面から消えるまで待つ。**消えたら true、時間切れなら false。
    async fn operation_question_gone(&self, id: &str, on: &str, how_long: Duration) -> bool {
        let mut asked = self.operation_request.subscribe();
        let still_asking = |ask: &Option<OperationAsk>| {
            ask.as_ref()
                .is_some_and(|ask| ask.id == id && ask.connection == on)
        };
        tokio::time::timeout(how_long, async {
            while still_asking(&asked.borrow_and_update()) {
                if asked.changed().await.is_err() {
                    // 実行体が畳まれた。**待つ相手が居ないので、消えたものとして扱います。**
                    return;
                }
            }
        })
        .await
        .is_ok()
    }

    /// **端末の問いが画面から消えるまで待つ。**消えたら true、時間切れなら false。
    async fn console_question_gone(&self, how_long: Duration) -> bool {
        let mut asked = self.console_request_changed.subscribe();
        tokio::time::timeout(how_long, async {
            while self.console_asked_on().await.is_some() {
                if asked.changed().await.is_err() {
                    return;
                }
            }
        })
        .await
        .is_ok()
    }

    /// **人がその操作を許したか**（1 回きりの札か、「外すまで許可」）。札は使いません。
    async fn operation_allowed(&self, id: &str, on: &str) -> bool {
        let approved = self.operation_approvals.lock().await.iter().any(|held| {
            held.id == id && held.connection == on && held.at.elapsed() < APPROVAL_LIVES_FOR
        });
        approved
            || self.standing.lock().await.contains(&StandingAllowance {
                operation: id.to_owned(),
                connection: on.to_owned(),
            })
    }
}
