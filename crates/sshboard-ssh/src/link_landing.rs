//! 書き込み許可ディレクトリの中のリンクが、**どこへ着くか**。
//!
//! 設定の画面で、人が「許した場所の中に、外へ抜けるリンクが無いか」を見るためのものです。
//! **判定は AI の書き込みを断るときと同じ出どころ**（サーバーの `realpath` と
//! `WriteScope::permits_resolved`）を使います。画面だけ別の解き方をすると、
//! 「中と出ているのに断られる」「外と出ているのに書ける」が起きます。
//!
//! リンクを探すのはここではありません（`find` を 1 回走らせる方が速い）。
//! ここは、渡されたリンクを 1 本ずつ解くだけです。

use sshboard_band::Actor;

use crate::session::{real_path, SshError, SshSession};
use crate::write_scope::WriteScope;

/// リンク 1 本の着く先。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkLanding {
    /// リンクそのものの場所（渡された綴りのまま）。
    pub path: String,
    /// リンクに書いてある先（`readlink`）。**読めなければ `None`**。
    pub spelled: Option<String>,
    pub lands: Landing,
}

/// 着く先が、書き込み許可ディレクトリの中か外か。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landing {
    /// 中に着く。`real` はサーバーが解いた先。
    Inside { real: String },
    /// **外へ出る**。AI がこのリンク越しに書こうとすると断られます。
    Outside { real: String },
    /// 先が無いか、辿れない（権限・輪）。
    Nowhere,
}

impl SshSession {
    /// 渡したリンクを 1 本ずつ解き、いまの書き込み許可ディレクトリの中か外かを返す。
    ///
    /// **先に帯へ出します**（何を見に行ったかを人が見られるように）。
    pub async fn where_links_land(
        &self,
        actor: Actor,
        links: &[String],
    ) -> Result<Vec<LinkLanding>, SshError> {
        self.show(actor, &format!("realpath （リンク {} 本）", links.len()))
            .await?;
        let sftp = self.sftp().await?;
        let scope = self.write_scope();
        let mut real_roots = Vec::with_capacity(scope.roots().len());
        for root in scope.roots() {
            real_roots.push(real_path(&sftp, root).await?);
        }

        let mut landed = Vec::with_capacity(links.len());
        for link in links {
            let spelled = sftp.read_link(link.as_str()).await.ok();
            // **先に、辿った先が在るかを見る。**OpenSSH の realpath は最後の 1 段が
            // 無くても綴りを返すので（実測・2026-12-24）、解けたことは「在る」ではない。
            let reachable = sftp.metadata(link.as_str()).await.is_ok();
            let lands = match sftp.canonicalize(link.as_str()).await {
                Ok(real) if reachable => classify(&real_roots, real),
                // 先が無い・権限・輪。**中と決めない。**
                _ => Landing::Nowhere,
            };
            landed.push(LinkLanding {
                path: link.clone(),
                spelled,
                lands,
            });
        }
        Ok(landed)
    }
}

/// AI を断るときと同じ規則で、中か外かを決める。リンクの先はディレクトリのことが多いので
/// ディレクトリとして見ます（許可ディレクトリそのものに着くリンクも「中」）。
fn classify(real_roots: &[String], real: String) -> Landing {
    match WriteScope::permits_resolved(real_roots, &real, true) {
        Ok(()) => Landing::Inside { real },
        Err(_) => Landing::Outside { real },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_under_a_root_is_inside_and_the_root_itself_too() {
        let roots = vec!["/srv/app".to_string()];
        assert_eq!(
            classify(&roots, "/srv/app/sub".into()),
            Landing::Inside {
                real: "/srv/app/sub".into()
            }
        );
        assert_eq!(
            classify(&roots, "/srv/app".into()),
            Landing::Inside {
                real: "/srv/app".into()
            }
        );
    }

    #[test]
    fn a_neighbour_that_only_shares_the_prefix_is_outside() {
        // `/srv/app-old` は `/srv/app` の下ではない。
        let roots = vec!["/srv/app".to_string()];
        assert_eq!(
            classify(&roots, "/srv/app-old".into()),
            Landing::Outside {
                real: "/srv/app-old".into()
            }
        );
    }

    #[test]
    fn with_no_roots_everything_is_outside() {
        assert_eq!(
            classify(&[], "/srv/app".into()),
            Landing::Outside {
                real: "/srv/app".into()
            }
        );
    }
}
