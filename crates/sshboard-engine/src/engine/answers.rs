//! **人の答えを、あとから読めるようにする**（2026-12-07・別の席からの報告）。
//!
//! 席の呼びが先に時間切れになると、問いが消えたことしか分からず、
//! **許可されたのか断られたのか**を区別できませんでした。
//! 呼び直してよいか（許可済み・まだ走っていない）を判断できるよう、最後の答えを持ちます。

use super::{Engine, APPROVAL_LIVES_FOR};

/// 最後に人が答えた、操作の問い。**秘密は載りません。**
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationAnswer {
    pub operation_id: String,
    pub connection: String,
    /// 許可したか（false なら断った）。
    pub approved: bool,
    /// **許可済みで、まだ走っていない**（呼び直せば走る）。
    pub waiting_to_run: bool,
}

/// 覚えておく形（走ったかどうかは、札の残りから毎回読む）。
#[derive(Debug, Clone)]
pub(crate) struct Answered {
    pub(crate) id: String,
    pub(crate) connection: String,
    pub(crate) approved: bool,
}

impl Engine {
    /// 最後に人が答えた操作の問い。新しい問いが出たら、前の答えは消えます。
    pub async fn last_operation_answer(&self) -> Option<OperationAnswer> {
        let answered = self.last_answer.lock().await.clone()?;
        let waiting_to_run = answered.approved
            && self.operation_approvals.lock().await.iter().any(|held| {
                held.id == answered.id
                    && held.connection == answered.connection
                    && held.at.elapsed() < APPROVAL_LIVES_FOR
            });
        Some(OperationAnswer {
            operation_id: answered.id,
            connection: answered.connection,
            approved: answered.approved,
            waiting_to_run,
        })
    }

    pub(crate) async fn remember_answer(&self, id: &str, connection: &str, approved: bool) {
        *self.last_answer.lock().await = Some(Answered {
            id: id.to_owned(),
            connection: connection.to_owned(),
            approved,
        });
    }

    pub(crate) async fn forget_answer(&self) {
        *self.last_answer.lock().await = None;
    }
}
