//! 書き込み許可ディレクトリの中のリンクを、**設定の画面で一覧に出す**（2026-12-24）。
//!
//! 外の席から「許可ディレクトリの中のリンクを通すと、AI の書き込みが断られる」と報告があった。
//! 断られるのは狙いどおりだが、**断られてから気づく**のでは遅い。人が先に見られるようにする。
//!
//! 探すのは `find` 1 回（深さと件数を切る・`probes::links_under`）、
//! 先を解くのは AI を断るときと同じ `realpath`（`SshSession::where_links_land`）。

use sshboard_band::Actor;
use sshboard_ssh::LinkLanding;

use super::Engine;
use crate::EngineError;

/// 一度に見せるリンクの上限。**切ったら切ったと言う**（`cut_short`）。
/// 1 本ごとに往復が 2〜3 回あるので、ここで時間の上限も決まります。
pub const MAX_FENCE_LINKS: u32 = 200;

/// 許可ディレクトリの中のリンク。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FenceLinks {
    /// 名前順。**並びが毎回変わると人が見失う。**
    pub links: Vec<LinkLanding>,
    /// 上限で切った（ほかにもある）。
    pub cut_short: bool,
}

impl Engine {
    /// いま開いている接続の、書き込み許可ディレクトリの中のリンクと、その着く先。
    ///
    /// **許可ディレクトリが空なら、何も走らせません**（探す場所が無い）。
    pub async fn links_in_write_roots(&self, actor: Actor) -> Result<FenceLinks, EngineError> {
        self.links_in_write_roots_up_to(actor, MAX_FENCE_LINKS)
            .await
    }

    /// 上限を決めて調べる（上限で切れることを試すために分けてあります）。
    pub async fn links_in_write_roots_up_to(
        &self,
        actor: Actor,
        limit: u32,
    ) -> Result<FenceLinks, EngineError> {
        // 一覧を書き換えた直後でも、**いまの許可**で調べる。
        self.sync_write_scopes().await;
        let session = self.session().await?;
        let roots = session.write_scope().roots().to_vec();
        if roots.is_empty() {
            return Ok(FenceLinks {
                links: Vec::new(),
                cut_short: false,
            });
        }

        // 1 本多く頼む。**返ってきた数が上限を超えたら、切った。**
        let command = crate::probes::links_under(&roots, limit.saturating_add(1))
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        let ran = self.exec(actor, &command).await?;
        let mut found: Vec<String> = ran
            .out
            .lines()
            .map(str::to_owned)
            .filter(|line| !line.is_empty())
            .collect();
        found.sort();
        let cut_short = found.len() > limit as usize;
        found.truncate(limit as usize);

        let links = session.where_links_land(actor, &found).await?;
        Ok(FenceLinks { links, cut_short })
    }
}
