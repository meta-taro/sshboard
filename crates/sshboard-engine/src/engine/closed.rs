//! **いつ・なぜ切れたかを、あとから読める**（2026-12-07・別の席からの報告）。
//!
//! 朝に繋いだ接続が 2 時間半後には切れていて、読みに行って初めて
//! 「まだサーバーに繋がっていません」と分かりました。いつ切れたのか、
//! 人が切ったのか網が切ったのかも分かりませんでした。
//! `session_status` に、接続ごとの最後の切れ方を出します。

use sshboard_band::Actor;

use super::Engine;

/// 接続ごとの、最後に切れたときの記録。**接続先は載りません**（識別子だけ）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedConnection {
    pub connection: String,
    /// sshboard が切れたと気づいた時刻（UNIX 秒）。網が切ったときは、
    /// 次に表を読んだときに気づくので、実際に切れたのはこれより前のことがあります。
    pub noticed_at: u64,
    /// `human` / `ai`（どちらかが切った）か `network`（相手か網が切った）。
    pub by: &'static str,
    /// 人へ伝える一言。
    pub why: &'static str,
}

/// 切れた 1 件を記録の形にする。
pub(crate) fn closed_record(
    connection: &str,
    by: Option<Actor>,
    noticed_at: u64,
) -> ClosedConnection {
    let (by, why) = match by {
        Some(Actor::Human) => ("human", "人が画面で切りました"),
        Some(Actor::Ai) => ("ai", "AI が disconnect で切りました"),
        None => (
            "network",
            "相手か網が切りました（sshboard は切っていません）。connect で繋ぎ直してください",
        ),
    };
    ClosedConnection {
        connection: connection.to_owned(),
        noticed_at,
        by,
        why,
    }
}

pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

impl Engine {
    /// 接続ごとの、最後に切れたときの記録（いま開いているものは除く）。
    pub async fn closed_connections(&self) -> Vec<ClosedConnection> {
        self.drop_dead().await;
        let held = self.held.lock().await;
        held.closed
            .values()
            .filter(|closed| !held.live.contains_key(&closed.connection))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_nobody_asked_for_is_put_on_the_network_and_says_how_to_recover() {
        let got = closed_record("web", None, 100);
        assert_eq!(got.by, "network");
        assert!(got.why.contains("繋ぎ直"), "{}", got.why);
        assert_eq!(got.noticed_at, 100);
    }

    #[test]
    fn a_close_someone_asked_for_names_who() {
        assert_eq!(closed_record("web", Some(Actor::Human), 1).by, "human");
        assert_eq!(closed_record("web", Some(Actor::Ai), 1).by, "ai");
    }
}
