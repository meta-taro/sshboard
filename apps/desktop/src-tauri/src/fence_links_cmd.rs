//! 設定の画面から、**書き込み許可ディレクトリの中のリンクと、その着く先**を調べる口。
//!
//! 人が［調べる］を押したときだけ走ります（`find` を 1 回と、リンクごとの `realpath`）。
//! 判定は AI の書き込みを断るときと同じ出どころです（`Engine::links_in_write_roots`）。

use std::sync::Arc;

use serde::Serialize;
use sshboard_band::Actor;
use sshboard_engine::{Engine, FenceLinks, Landing, LinkLanding};
use tauri::State;

use crate::screen_failure::ScreenFailure;

/// 画面へ返すリンク 1 本。
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShownLink {
    pub path: String,
    /// リンクに書いてある先。読めなければ `None`。
    pub spelled: Option<String>,
    /// `inside` / `outside` / `nowhere`。
    pub lands: &'static str,
    /// サーバーが解いた先。先が無ければ `None`。
    pub real: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShownFenceLinks {
    pub links: Vec<ShownLink>,
    pub cut_short: bool,
}

/// 名指しした接続の、書き込み許可ディレクトリの中のリンク。
#[tauri::command]
pub async fn remote_fence_links(
    connection: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<ShownFenceLinks, ScreenFailure> {
    engine
        .on(&connection, engine.links_in_write_roots(Actor::Human))
        .await
        .map(shown)
        .map_err(ScreenFailure::from)
}

fn shown(found: FenceLinks) -> ShownFenceLinks {
    ShownFenceLinks {
        links: found.links.into_iter().map(shown_link).collect(),
        cut_short: found.cut_short,
    }
}

fn shown_link(link: LinkLanding) -> ShownLink {
    let (lands, real) = match link.lands {
        Landing::Inside { real } => ("inside", Some(real)),
        Landing::Outside { real } => ("outside", Some(real)),
        Landing::Nowhere => ("nowhere", None),
    };
    ShownLink {
        path: link.path,
        spelled: link.spelled,
        lands,
        real,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_landing_reaches_the_screen_as_a_word_and_the_resolved_place() {
        let found = FenceLinks {
            links: vec![
                LinkLanding {
                    path: "/r/in".into(),
                    spelled: Some("sub".into()),
                    lands: Landing::Inside {
                        real: "/r/sub".into(),
                    },
                },
                LinkLanding {
                    path: "/r/out".into(),
                    spelled: Some("/etc".into()),
                    lands: Landing::Outside {
                        real: "/etc".into(),
                    },
                },
                LinkLanding {
                    path: "/r/gone".into(),
                    spelled: None,
                    lands: Landing::Nowhere,
                },
            ],
            cut_short: true,
        };

        let screen = shown(found);

        assert!(screen.cut_short);
        let words: Vec<_> = screen.links.iter().map(|l| l.lands).collect();
        assert_eq!(words, vec!["inside", "outside", "nowhere"]);
        assert_eq!(screen.links[1].real.as_deref(), Some("/etc"));
        assert_eq!(screen.links[2].real, None);
        let json = serde_json::to_string(&screen.links[0]).expect("JSON");
        assert!(json.contains("\"spelled\":\"sub\""), "実際: {json}");
    }
}
