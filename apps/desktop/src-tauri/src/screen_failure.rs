//! **人の画面へ返す、断った理由**（エンジンと SSH の断り）。
//!
//! このアプリの中で起きる断り（接続の一覧・資格情報ストア・書き出し）は `screen_failure_app.rs` に在ります。
//!
//! 画面は 11 の言語で出ます。エンジンの文（[`EngineError`] の表示）は日本語で、
//! AI に向けた書き方（強調の記号・MCP のツール名）も混ざるので、**そのまま画面へ流しません。**
//! ここからは文ではなく**符丁**（`code`）と値を渡し、文は画面の側で組みます
//! （パスワード管理の `VaultFailure` と同じ形）。
//!
//! **AI が読む文は変えません。**MCP は今までどおり、エンジンの表示をそのまま返します。
//!
//! 符丁を持たない理由（AI にしか起きないもの・自由な文で届くもの）は `other` で渡し、
//! 元の文は `detail` に入れます。画面は `detail` を「詳細」の中にだけ出すので、何も失われません。

use serde::Serialize;
use sshboard_engine::{EngineError, SshError};

/// 断った理由。`code` で文を選び、パスや数は別の欄で渡します。
///
/// 字の欄を `Box<str>` にしているのは、失敗の側を小さく保つためです
/// （どの命令も `Result` で返すので、大きいと成功のときにも同じだけ運ぶことになります）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenFailure {
    /// 理由の符丁。画面の文言の鍵（`fail.<code>`）と揃えます。
    pub code: &'static str,
    /// どのパスの話か。
    pub path: Option<Box<str>>,
    /// 何件かまとめて送ったうちの、どれで止まったか（上げる・落とす）。
    pub item: Option<Box<str>>,
    /// どの接続の話か。**識別子だけ**（ホスト名は入りません）。
    pub id: Option<Box<str>>,
    /// 本数。
    pub count: Option<u64>,
    /// 上限。
    pub limit: Option<u64>,
    /// 元の文や、OS・サーバーが言った理由。**画面は「詳細」の中にだけ出します。**
    pub detail: Option<Box<str>>,
}

impl ScreenFailure {
    pub(crate) fn of(code: &'static str) -> Self {
        Self {
            code,
            ..Self::default()
        }
    }

    pub(crate) fn with_detail(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            detail: Some(detail.into().into_boxed_str()),
            ..Self::of(code)
        }
    }

    pub(crate) fn at(code: &'static str, path: impl Into<String>) -> Self {
        Self {
            path: Some(path.into().into_boxed_str()),
            ..Self::of(code)
        }
    }

    /// どの接続（や点検・操作）の話かを、識別子で添える。
    pub(crate) fn about(code: &'static str, id: impl Into<String>) -> Self {
        Self {
            id: Some(id.into().into_boxed_str()),
            ..Self::of(code)
        }
    }

    /// 何件かのうち、どれで止まったかを添える。
    pub fn for_item(self, item: impl Into<String>) -> Self {
        Self {
            item: Some(item.into().into_boxed_str()),
            ..self
        }
    }

    /// 画面に出すには大きすぎる。
    pub fn too_large(path: impl Into<String>, limit: u64) -> Self {
        Self {
            limit: Some(limit),
            ..Self::at("tooLarge", path)
        }
    }

    /// 権限が 8 進数 3〜4 桁の形をしていない。
    pub fn bad_mode(typed: impl Into<String>) -> Self {
        Self::with_detail("badMode", typed)
    }

    /// 手元のパスからファイル名を取り出せない。
    pub fn no_file_name(path: impl Into<String>) -> Self {
        Self::at("noFileName", path)
    }

    /// 落とし先のディレクトリが手元に無い。
    pub fn local_dir_missing(path: impl Into<String>) -> Self {
        Self::at("localDirMissing", path)
    }

    /// 同じ名前が手元に在る（上書きは人が選んだときだけ）。
    pub fn local_exists(item: impl Into<String>) -> Self {
        Self::of("localExists").for_item(item)
    }

    /// 手元の 1 階層分の名前として受け取れない名前。
    pub fn unsafe_name(item: impl Into<String>) -> Self {
        Self::of("unsafeName").for_item(item)
    }

    /// 手元のディレクトリを読めない。
    pub fn local_unreadable(path: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            detail: Some(why.into().into_boxed_str()),
            ..Self::at("localUnreadable", path)
        }
    }

    /// 手元の起点（home）が分からない。
    pub fn no_home() -> Self {
        Self::of("noHome")
    }
}

/// 握っている側ごとに符丁を分けます（語順が言語ごとに違うので、文を丸ごと分けて持つ）。
fn held_by(holder: &str) -> &'static str {
    // エンジンは握っている側を日本語の語で持っています（AI が読む文に差し込むため）。
    if holder == "AI" {
        "consoleHeldByAi"
    } else {
        "consoleHeldByPerson"
    }
}

pub(crate) fn count(value: usize) -> Option<u64> {
    Some(u64::try_from(value).unwrap_or(u64::MAX))
}

impl From<EngineError> for ScreenFailure {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::NotConnected => Self::of("notConnected"),
            EngineError::NoTarget { open } => Self {
                count: count(open),
                ..Self::of("noTarget")
            },
            EngineError::NotOpen { id } => Self::about("notOpen", id),
            EngineError::UnknownConnection(id) => Self::about("unknownConnection", id),
            // 名前は載せません。画面は識別子から自分で引けます。
            EngineError::AlreadyConnected { id, .. } => Self::about("alreadyConnected", id),
            // 鍵のパスは持っていません。読めた形式の名前だけを詳細に入れます。
            EngineError::UnusableKey { id, format } => Self {
                detail: Some(format.into_boxed_str()),
                ..Self::about("unusableKey", id)
            },
            EngineError::GrantTooLong { max_hours } => Self {
                limit: Some(max_hours),
                ..Self::of("grantTooLong")
            },
            EngineError::NoHostKeyAsk(id) => Self::about("noHostKeyAsk", id),
            EngineError::NotAllowed { id } => Self::about("notAllowed", id),
            EngineError::Allowlist(detail) => Self::with_detail("allowlistUnreadable", detail),
            EngineError::Checks(detail) => Self::with_detail("checksUnreadable", detail),
            EngineError::UnknownCheck { id, path, .. } => Self {
                path: Some(path.into_boxed_str()),
                ..Self::about("unknownCheck", id)
            },
            EngineError::Connections(detail) => Self::with_detail("connectionsUnreadable", detail),
            EngineError::ConsoleHeldByOther { holder } => Self::of(held_by(&holder)),
            EngineError::ConsoleNotOpen => Self::of("consoleNotOpen"),
            EngineError::ConsoleAmbiguous { open } => Self {
                count: count(open),
                ..Self::of("consoleAmbiguous")
            },
            EngineError::ConsoleLimitReached { limit } => Self {
                limit: count(limit),
                ..Self::of("consoleLimit")
            },
            EngineError::Local(detail) => Self::with_detail("localFile", detail),
            EngineError::Ssh(error) => Self::from(error),
            // ここから下は、人の画面の操作からは届かないか（AI にだけ起きる）、
            // 自由な文で届くものです。**並べて書きます** —— 種類が増えた日に、
            // ここでコンパイルが止まり、画面に出す文を決めることになります。
            //
            // 値の断り（`BadArgument`）は中身が文なので、ここでは分けられません。
            // 人の画面に届く 3 つ（パスワード抜きの「今後も許可」・足すと読めなくなる
            // 操作の一覧と点検表）は、**呼んだ命令の側で**符丁に写します（`screen_failure_app.rs`）。
            other @ (EngineError::PassphraseNeeded { .. }
            | EngineError::ConsoleApprovalNeeded
            | EngineError::ConsoleOnOtherConnection { .. }
            | EngineError::HumanOnly
            | EngineError::UntrustedHost { .. }
            | EngineError::OperationNotAllowed { .. }
            | EngineError::OperationCeiling { .. }
            | EngineError::BadArgument(_)
            | EngineError::ProposalPending { .. }
            | EngineError::OperationApprovalNeeded { .. }
            | EngineError::OperationRefused { .. }
            | EngineError::ConsoleRefused
            | EngineError::RemoteApprovalRefused { .. }
            | EngineError::SavedLoginUnknown { .. }
            | EngineError::SavedLoginAmbiguous { .. }
            | EngineError::SavedLoginLocked
            | EngineError::SavedLoginDeclined
            | EngineError::SavedLoginNoAnswer
            | EngineError::SavedLoginAskChanged
            | EngineError::SavedLoginAwayRefused { .. }
            | EngineError::SavedLoginRefused { .. }) => {
                Self::with_detail("other", other.to_string())
            }
        }
    }
}

impl From<SshError> for ScreenFailure {
    fn from(error: SshError) -> Self {
        match error {
            SshError::Connect(detail) => Self::with_detail("connectFailed", detail),
            SshError::Authenticate(detail) => Self::with_detail("authFailed", detail),
            SshError::Command(detail) => Self::with_detail("serverFailed", detail),
            SshError::Silent { seconds } => Self {
                count: Some(seconds),
                ..Self::of("serverSilent")
            },
            SshError::NotShown(detail) => Self::with_detail("notShown", detail),
            SshError::NoSuchPath(path) => Self::at("noSuchPath", path),
            SshError::PermissionDenied(path) => Self::at("permissionDenied", path),
            SshError::AlreadyExists(path) => Self::at("alreadyExists", path),
            SshError::IsDirectory(path) => Self::at("isDirectory", path),
            SshError::ServerRefusedWrite {
                path,
                parent,
                parent_facts,
            } => Self {
                detail: Some(
                    match parent_facts {
                        Some(facts) => format!("{parent}: {facts}"),
                        None => parent,
                    }
                    .into_boxed_str(),
                ),
                ..Self::at("serverRefusedWrite", path)
            },
            // 囲いは AI にだけ掛かり、ホスト鍵の問いは繋ぐ所で構造のまま返しています。
            other @ (SshError::WriteRefused(_) | SshError::UntrustedHost { .. }) => {
                Self::with_detail("other", other.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_of(error: EngineError) -> &'static str {
        ScreenFailure::from(error).code
    }

    #[test]
    fn 繋がっていない理由を_三つに分けたまま渡す() {
        assert_eq!(code_of(EngineError::NotConnected), "notConnected");

        let no_target = ScreenFailure::from(EngineError::NoTarget { open: 2 });
        assert_eq!(no_target.code, "noTarget");
        assert_eq!(no_target.count, Some(2));

        let stale = ScreenFailure::from(EngineError::NotOpen {
            id: "test-a".to_owned(),
        });
        assert_eq!(stale.code, "notOpen");
        assert_eq!(stale.id.as_deref(), Some("test-a"));
    }

    #[test]
    fn 接続一覧の話は_識別子と理由を分けて渡す() {
        let unknown = ScreenFailure::from(EngineError::UnknownConnection("test-a".to_owned()));
        assert_eq!(unknown.code, "unknownConnection");
        assert_eq!(unknown.id.as_deref(), Some("test-a"));

        let unreadable = ScreenFailure::from(EngineError::Connections("x".to_owned()));
        assert_eq!(unreadable.code, "connectionsUnreadable");
        assert_eq!(unreadable.detail.as_deref(), Some("x"));
    }

    #[test]
    fn 端末の断りは_数と握っている側を値で渡す() {
        let held = ScreenFailure::from(EngineError::ConsoleHeldByOther {
            holder: "AI".to_owned(),
        });
        assert_eq!(held.code, "consoleHeldByAi");

        let by_person = ScreenFailure::from(EngineError::ConsoleHeldByOther {
            holder: "人".to_owned(),
        });
        assert_eq!(by_person.code, "consoleHeldByPerson");

        assert_eq!(code_of(EngineError::ConsoleNotOpen), "consoleNotOpen");

        let two = ScreenFailure::from(EngineError::ConsoleAmbiguous { open: 2 });
        assert_eq!(two.code, "consoleAmbiguous");
        assert_eq!(two.count, Some(2));

        let full = ScreenFailure::from(EngineError::ConsoleLimitReached { limit: 4 });
        assert_eq!(full.code, "consoleLimit");
        assert_eq!(full.limit, Some(4));
    }

    /// Issue #35 の例。英語の画面に、ツール名を案内する日本語の文が出ていました。
    #[test]
    fn 端末が二本あるときの断りに_ai_向けの文を載せない() {
        let two = ScreenFailure::from(EngineError::ConsoleAmbiguous { open: 2 });

        assert_eq!(two.detail, None);
        let sent = serde_json::to_string(&two).unwrap();
        assert!(!sent.contains("list_consoles"), "{sent}");
        assert!(!sent.contains("**"), "{sent}");
    }

    #[test]
    fn サーバーが返した断りは_パスを値で渡す() {
        let path = || "/srv/app/app.conf".to_owned();

        let missing = ScreenFailure::from(EngineError::Ssh(SshError::NoSuchPath(path())));
        assert_eq!(missing.code, "noSuchPath");
        assert_eq!(missing.path.as_deref(), Some(path().as_str()));

        let denied = ScreenFailure::from(EngineError::Ssh(SshError::PermissionDenied(path())));
        assert_eq!(denied.code, "permissionDenied");
        assert_eq!(denied.path.as_deref(), Some(path().as_str()));

        let exists = ScreenFailure::from(EngineError::Ssh(SshError::AlreadyExists(path())));
        assert_eq!(exists.code, "alreadyExists");
        assert_eq!(exists.path.as_deref(), Some(path().as_str()));

        let dir = ScreenFailure::from(EngineError::Ssh(SshError::IsDirectory(path())));
        assert_eq!(dir.code, "isDirectory");
        assert_eq!(dir.path.as_deref(), Some(path().as_str()));
    }

    #[test]
    fn サーバーの権限で書けなかったときは_親の様子を詳細に入れる() {
        let refused = |parent_facts: Option<&str>| {
            ScreenFailure::from(EngineError::Ssh(SshError::ServerRefusedWrite {
                path: "/srv/app/app.conf".to_owned(),
                parent: "/srv/app".to_owned(),
                parent_facts: parent_facts.map(str::to_owned),
            }))
        };

        let known = refused(Some("uid 48"));
        assert_eq!(known.code, "serverRefusedWrite");
        assert_eq!(known.path.as_deref(), Some("/srv/app/app.conf"));
        assert_eq!(known.detail.as_deref(), Some("/srv/app: uid 48"));

        assert_eq!(refused(None).detail.as_deref(), Some("/srv/app"));
    }

    #[test]
    fn 相手が言った理由は_詳細として添える() {
        let cases = [
            (SshError::Connect("x".to_owned()), "connectFailed"),
            (SshError::Authenticate("x".to_owned()), "authFailed"),
            (SshError::Command("x".to_owned()), "serverFailed"),
            (SshError::NotShown("x".to_owned()), "notShown"),
        ];
        for (error, code) in cases {
            let sent = ScreenFailure::from(EngineError::Ssh(error));
            assert_eq!(sent.code, code);
            assert_eq!(sent.detail.as_deref(), Some("x"), "{code}");
        }

        let local = ScreenFailure::from(EngineError::Local("x".to_owned()));
        assert_eq!(local.code, "localFile");
        assert_eq!(local.detail.as_deref(), Some("x"));
    }

    /// Issue #38。提案・点検・接続・期限付きの許可の断りは、`other` に落としていました。
    #[test]
    fn 接続と点検と許可の断りは_識別子と数を値で渡す() {
        let open = ScreenFailure::from(EngineError::AlreadyConnected {
            id: "test-a".to_owned(),
            name: "Test A".to_owned(),
        });
        assert_eq!(open.code, "alreadyConnected");
        assert_eq!(open.id.as_deref(), Some("test-a"));

        let key = ScreenFailure::from(EngineError::UnusableKey {
            id: "test-a".to_owned(),
            format: "OpenSSH public key".to_owned(),
        });
        assert_eq!(key.code, "unusableKey");
        assert_eq!(key.id.as_deref(), Some("test-a"));
        assert_eq!(key.detail.as_deref(), Some("OpenSSH public key"));

        let long = ScreenFailure::from(EngineError::GrantTooLong { max_hours: 24 });
        assert_eq!(long.code, "grantTooLong");
        assert_eq!(long.limit, Some(24));

        let no_ask = ScreenFailure::from(EngineError::NoHostKeyAsk("test-a".to_owned()));
        assert_eq!(no_ask.code, "noHostKeyAsk");
        assert_eq!(no_ask.id.as_deref(), Some("test-a"));

        let refused = ScreenFailure::from(EngineError::NotAllowed {
            id: "disk".to_owned(),
        });
        assert_eq!(refused.code, "notAllowed");
        assert_eq!(refused.id.as_deref(), Some("disk"));
        // 元の文は AI に次の一手（ツール名）を案内する。**人の画面へは載せない。**
        assert_eq!(refused.detail, None);

        let list = ScreenFailure::from(EngineError::Allowlist("x".to_owned()));
        assert_eq!(list.code, "allowlistUnreadable");
        assert_eq!(list.detail.as_deref(), Some("x"));

        let checks = ScreenFailure::from(EngineError::Checks("x".to_owned()));
        assert_eq!(checks.code, "checksUnreadable");
        assert_eq!(checks.detail.as_deref(), Some("x"));

        let unknown = ScreenFailure::from(EngineError::UnknownCheck {
            id: "disk".to_owned(),
            have: vec!["load".to_owned()],
            path: "/x/checks.toml".to_owned(),
        });
        assert_eq!(unknown.code, "unknownCheck");
        assert_eq!(unknown.id.as_deref(), Some("disk"));
        assert_eq!(unknown.path.as_deref(), Some("/x/checks.toml"));
    }

    /// 「サーバーが通さなかった」のうち、返事が無くて打ち切ったものは分けて言う。
    #[test]
    fn 返事が無くて打ち切ったときは_秒数を値で渡す() {
        let silent = ScreenFailure::from(EngineError::Ssh(SshError::Silent { seconds: 120 }));

        assert_eq!(silent.code, "serverSilent");
        assert_eq!(silent.count, Some(120));
        assert_eq!(silent.detail, None);
    }

    /// 符丁の無い理由も、黙って捨てない。元の文は「詳細」で読めます。
    #[test]
    fn 符丁の無い理由は_other_にして_元の文を詳細に残す() {
        let cases = [
            EngineError::BadArgument("値が足りません".to_owned()),
            EngineError::ConsoleApprovalNeeded,
            EngineError::HumanOnly,
            EngineError::SavedLoginLocked,
        ];
        for error in cases {
            let raw = error.to_string();
            let sent = ScreenFailure::from(error);

            assert_eq!(sent.code, "other", "{raw}");
            assert_eq!(sent.detail.as_deref(), Some(raw.as_str()));
        }
    }

    #[test]
    fn 画面の側で決めた断りも_同じ形で渡す() {
        let big = ScreenFailure::too_large("/var/log/app.log", 8);
        assert_eq!(big.code, "tooLarge");
        assert_eq!(big.path.as_deref(), Some("/var/log/app.log"));
        assert_eq!(big.limit, Some(8));

        let mode = ScreenFailure::bad_mode("u+x");
        assert_eq!(mode.code, "badMode");
        assert_eq!(mode.detail.as_deref(), Some("u+x"));

        assert_eq!(ScreenFailure::no_file_name("x").code, "noFileName");
        assert_eq!(
            ScreenFailure::local_dir_missing("x").code,
            "localDirMissing"
        );
        assert_eq!(ScreenFailure::no_home().code, "noHome");

        let exists = ScreenFailure::local_exists("app.conf");
        assert_eq!(exists.code, "localExists");
        assert_eq!(exists.item.as_deref(), Some("app.conf"));

        let unsafe_name = ScreenFailure::unsafe_name("../x");
        assert_eq!(unsafe_name.code, "unsafeName");
        assert_eq!(unsafe_name.item.as_deref(), Some("../x"));

        let unreadable = ScreenFailure::local_unreadable("x", "denied");
        assert_eq!(unreadable.code, "localUnreadable");
        assert_eq!(unreadable.detail.as_deref(), Some("denied"));
    }

    #[test]
    fn 何件かのうち_どれで止まったかを添えられる() {
        let stopped = ScreenFailure::from(EngineError::Ssh(SshError::NoSuchPath(
            "/srv/app/b.conf".to_owned(),
        )))
        .for_item("b.conf");

        assert_eq!(stopped.code, "noSuchPath");
        assert_eq!(stopped.item.as_deref(), Some("b.conf"));
    }

    #[test]
    fn 画面へは_camel_case_で渡り_無い欄は_null() {
        let sent = serde_json::to_value(ScreenFailure::from(EngineError::ConsoleAmbiguous {
            open: 2,
        }))
        .unwrap();

        assert_eq!(
            sent,
            serde_json::json!({
                "code": "consoleAmbiguous",
                "path": null,
                "item": null,
                "id": null,
                "count": 2,
                "limit": null,
                "detail": null,
            })
        );
    }
}
