//! **並びから落ちた項目を見つけて戻す。**
//!
//! 2 つのアプリが同時に id の並びを書くと、片方が足した id が落ちることがあります。
//! 項目とパスワードは OS のストアに残っているのに、一覧に出ません。
//! ここは、ストアに置いてある名前を並べて、そういう項目を並びへ戻します。
//!
//! - **足すだけです。**項目もパスワードも、並びの id も、1 つも消しません。
//! - **読めないものには触りません**（形が違う・知らない版・パスワードが無い）。

use std::collections::BTreeSet;

use super::{index, SecretBackend, Vault, VaultError, ENTRY_KEY_PREFIX, PASSWORD_KEY_PREFIX};

/// 並びへ戻す id の長さの上限（文字）。こちらが作る id は 16 文字です。
///
/// 長い id を並びへ足すと、並びの 1 件が OS の上限を超えて、並びごと書けなくなります。
/// 32 個入りの 1 件が上限に収まる長さで止めます（32 文字なら 1 件 1150 単位ほど）。
const MAX_RECOVERED_ID_CHARS: usize = 32;

/// 戻した結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovery {
    /// 並びへ戻した項目の題。
    pub titles: Vec<String>,
    /// 並びに無いが、戻さなかった件数（読めない・パスワードが無い、など）。**触っていません。**
    pub skipped: usize,
}

/// 並びへ置ける形の id か（JSON で伸びない文字だけ・長すぎない）。
fn is_listable(id: &str) -> bool {
    let is_plain = id
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_');
    !id.is_empty() && id.len() <= MAX_RECOVERED_ID_CHARS && is_plain
}

impl<B: SecretBackend> Vault<B> {
    /// 並びから落ちた項目を探して、並びへ戻す。**解錠されているときだけ。**
    ///
    /// 戻すのは、項目が読めて、パスワードも置いてあるものだけです。
    /// ほかは数えるだけで、触りません。
    ///
    /// # Errors
    ///
    /// 閉じている・目録が読めない・OS のストアが名前を並べられない
    /// （macOS・Windows・Linux のほかでは [`crate::SecretError::Unsupported`]）とき。
    pub fn recover_dropped(&self, now: u64) -> Result<Recovery, VaultError> {
        self.require_unlocked(now)?;
        let listed: BTreeSet<String> = index::read_chunks(&self.backend)?
            .into_iter()
            .flatten()
            .collect();
        let unlisted = self.ids_under(ENTRY_KEY_PREFIX)?;
        let unlisted: Vec<&String> = unlisted.difference(&listed).collect();
        // **パスワードは、名前があるかだけを見ます**（値を読まない）。
        let with_password = self.ids_under(PASSWORD_KEY_PREFIX)?;

        let found: Vec<(&String, String)> = unlisted
            .iter()
            .filter(|id| with_password.contains(**id))
            .filter_map(|id| self.readable_title(id).map(|title| (*id, title)))
            .collect();
        let skipped = unlisted.len() - found.len();
        if found.is_empty() {
            return Ok(Recovery {
                titles: Vec::new(),
                skipped,
            });
        }
        let ids: Vec<String> = found.iter().map(|(id, _)| (*id).clone()).collect();
        index::append_ids(&self.backend, &ids)?;
        Ok(Recovery {
            titles: found.into_iter().map(|(_, title)| title).collect(),
            skipped,
        })
    }

    /// その頭で置いてある名前の、うしろの id。
    fn ids_under(&self, prefix: &str) -> Result<BTreeSet<String>, VaultError> {
        Ok(self
            .backend
            .names_with_prefix(prefix)?
            .iter()
            .filter_map(|name| name.strip_prefix(prefix))
            .map(str::to_owned)
            .collect())
    }

    /// 戻してよい項目の題。**読めなければ `None`**（OS が断った・形が違う・知らない版）。
    ///
    /// 1 件が読めないことで、ほかの項目を戻すのを止めません。読めない件は、置いたままです。
    fn readable_title(&self, id: &str) -> Option<String> {
        if !is_listable(id) {
            return None;
        }
        match index::read_entry(&self.backend, id) {
            Ok(Some(entry)) => Some(entry.title),
            Ok(None) | Err(_) => None,
        }
    }
}
