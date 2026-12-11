//! **人の画面へ返す、断った理由**（接続の管理・書き出しと取り込み・出先の許可・設定）。
//!
//! [`ScreenFailure`] の続きです。あちらはエンジンと SSH の断りを符丁へ写します。
//! ここは、**エンジンを通らずにこのアプリの中で起きる断り**を写します ——
//! 接続の一覧のファイル・OS の資格情報ストア・暗号化した書き出し・`~/.ssh/config`。
//!
//! 作りは同じです。文ではなく符丁と値を渡し、元の文は `detail` に残します。
//! **種類を並べて書いてある**ので、種類が増えた日はコンパイルが止まります。

use sshboard_bundle::{BundleError, TransferError, MIN_PASSPHRASE_LEN};
use sshboard_connections::ssh_config::SshConfigError;
use sshboard_connections::{ConnectionsError, CONNECTION_TAG_MAX_CHARS};
use sshboard_credentials::SecretError;
use sshboard_engine::EngineError;

use crate::screen_failure::{count, ScreenFailure};

impl ScreenFailure {
    /// 書き出す接続が 1 つも選ばれていない。
    pub fn bundle_nothing_chosen() -> Self {
        Self::of("bundleNothingChosen")
    }

    /// 取り込むファイルを読めない。
    pub fn bundle_unreadable(why: impl Into<String>) -> Self {
        Self::with_detail("bundleUnreadable", why)
    }

    /// 手元へ書き出せない（接続の書き出し・帯の書き出し）。
    pub fn export_failed(why: impl Into<String>) -> Self {
        Self::with_detail("exportFailed", why)
    }

    /// 出先の許可の登録を始めていないのに、6 桁が届いた。
    pub fn remote_not_started() -> Self {
        Self::of("remoteNotStarted")
    }

    /// 認証アプリの 6 桁が合わない。
    pub fn remote_code_mismatch() -> Self {
        Self::of("remoteCodeMismatch")
    }

    /// 接続ごとの許可なのに、接続が選ばれていない。
    pub fn grant_needs_connection() -> Self {
        Self::of("grantNeedsConnection")
    }

    /// 期限が 1 時間に満たない。
    pub fn grant_too_short() -> Self {
        Self::of("grantTooShort")
    }

    /// 保存しようとした点検の案が、もう無い。
    pub fn check_proposal_gone() -> Self {
        Self::of("checkProposalGone")
    }

    /// 点検の案が、画面に出たあとで差し替わった。
    pub fn check_proposal_changed(id: impl Into<String>) -> Self {
        Self::about("checkProposalChanged", id)
    }

    /// 同じ id の操作が、もう登録されている。
    pub fn operation_exists(id: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            path: Some(path.into().into_boxed_str()),
            ..Self::about("operationExists", id)
        }
    }

    /// 「今後も許可」を、sudo のパスワードを入れずに押した。
    pub fn sudo_password_needed() -> Self {
        Self::of("sudoPasswordNeeded")
    }

    /// 操作を足すと、一覧が読めない形になる。**何も書いていません。**
    pub fn operations_unparsable(path: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            detail: Some(why.into().into_boxed_str()),
            ..Self::at("operationsUnparsable", path)
        }
    }

    /// 点検を足すと、点検表が読めない形になる。**何も書いていません。**
    pub fn checks_unparsable(path: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            detail: Some(why.into().into_boxed_str()),
            ..Self::at("checksUnparsable", path)
        }
    }

    /// 「今後も許可」の断りを写す。
    ///
    /// エンジンは「パスワードを入れてから」を値の断りとして文で返します。その口が値で断るのは
    /// そこだけなので、**パスワードを待つ問いに、何も入れずに押したとき**だけ言い換えます。
    pub fn from_standing_answer(error: EngineError, lacks_password: bool) -> Self {
        match error {
            EngineError::BadArgument(_) if lacks_password => Self::sudo_password_needed(),
            other => Self::from(other),
        }
    }

    /// 操作を登録するときの断りを写す。
    ///
    /// 同じ id が在る、は呼ぶ前に別の符丁で断っています。そのあとでエンジンが
    /// 値として断るのは、**足したあとの一覧が読めない形になるとき**です（書く前に確かめています）。
    pub fn from_operation_register(error: EngineError, path: impl Into<String>) -> Self {
        match error {
            EngineError::BadArgument(why) => Self::operations_unparsable(path, why),
            other => Self::from(other),
        }
    }

    /// 点検の案を保存するときの断りを写す。[`Self::from_operation_register`] と同じ考え方です。
    pub fn from_check_save(error: EngineError, path: impl Into<String>) -> Self {
        match error {
            EngineError::BadArgument(why) => Self::checks_unparsable(path, why),
            other => Self::from(other),
        }
    }

    /// MCP の口が立っていないのに、止めようとした。
    pub fn mcp_not_running() -> Self {
        Self::of("mcpNotRunning")
    }

    /// 設定を保存できない。
    pub fn setting_unsaved(why: impl Into<String>) -> Self {
        Self::with_detail("settingUnsaved", why)
    }

    /// 帯の記録を読めない。
    pub fn journal_unreadable(why: impl Into<String>) -> Self {
        Self::with_detail("journalUnreadable", why)
    }

    /// 符丁を決めていない理由。**元の文は詳細に残します。**
    pub fn unmapped(raw: impl Into<String>) -> Self {
        Self::with_detail("other", raw)
    }

    /// 上げるときに手元で起きた失敗は、「読めなかった」と言う。
    ///
    /// エンジンは手元の失敗を 1 つの種類で返します。**人が上げるときに起きるのは読み損ねだけ**です
    /// （手元の秘密を読ませない検査は、AI にだけ掛かります）。
    pub fn reading_local(self, path: impl Into<String>) -> Self {
        self.local_as("localUnreadable", path)
    }

    /// 落とすときに手元で起きた失敗は、「書けなかった」と言う。
    ///
    /// 「同じ名前が在る」「フォルダが無い」は、サーバーへ行く前に別の符丁で断っています。
    pub fn writing_local(self, path: impl Into<String>) -> Self {
        self.local_as("localUnwritable", path)
    }

    fn local_as(self, code: &'static str, path: impl Into<String>) -> Self {
        if self.code != "localFile" {
            return self;
        }
        Self {
            code,
            path: Some(path.into().into_boxed_str()),
            ..self
        }
    }
}

impl From<ConnectionsError> for ScreenFailure {
    fn from(error: ConnectionsError) -> Self {
        match error {
            ConnectionsError::Malformed { detail } => {
                Self::with_detail("connectionsMalformed", detail)
            }
            ConnectionsError::UnknownVersion { found } => Self {
                count: Some(u64::from(found)),
                ..Self::of("connectionsVersion")
            },
            ConnectionsError::DuplicateId { id } => Self::about("duplicateId", id),
            ConnectionsError::EmptyId => Self::of("emptyId"),
            ConnectionsError::UnknownColor { id, color } => Self {
                detail: Some(color.into_boxed_str()),
                ..Self::about("unknownColor", id)
            },
            ConnectionsError::TagTooLong { id, chars } => Self {
                count: count(chars),
                limit: count(CONNECTION_TAG_MAX_CHARS),
                ..Self::about("tagTooLong", id)
            },
            ConnectionsError::Io { detail } => Self::with_detail("connectionsIo", detail),
            ConnectionsError::NoConfigDirectory => Self::of("noConfigDir"),
        }
    }
}

impl From<SecretError> for ScreenFailure {
    fn from(error: SecretError) -> Self {
        match error {
            SecretError::Store(detail) => Self::with_detail("secretStore", detail),
            // 参照名は `password:<識別子>` の形で、秘密そのものは入っていません。
            SecretError::NotFound { reference } => Self::with_detail("secretNotFound", reference),
            // 名前を並べる口の話で、預ける・消す・読むからは届きません。
            other @ SecretError::Unsupported => Self::unmapped(other.to_string()),
        }
    }
}

impl From<BundleError> for ScreenFailure {
    fn from(error: BundleError) -> Self {
        match error {
            BundleError::WeakPassphrase => Self {
                limit: count(MIN_PASSPHRASE_LEN),
                ..Self::of("bundleWeakPassphrase")
            },
            BundleError::IncorrectPassphrase => Self::of("bundleWrongPassphrase"),
            BundleError::Corrupt => Self::of("bundleCorrupt"),
            BundleError::UnsupportedVersion(version) => Self {
                count: Some(u64::from(version)),
                ..Self::of("bundleVersion")
            },
            BundleError::Parse(why) => Self::with_detail("bundleNotOurs", why.to_string()),
            // 実装の誤りか、メモリ上の読み書きでしか起きません。
            other @ (BundleError::Serialize(_) | BundleError::Io(_)) => {
                Self::unmapped(other.to_string())
            }
        }
    }
}

impl From<TransferError> for ScreenFailure {
    fn from(error: TransferError) -> Self {
        match error {
            TransferError::UnknownConnection { id } => Self::about("unknownConnection", id),
            TransferError::SecretMissing { reference, detail } => {
                Self::with_detail("bundleSecretMissing", format!("{reference}: {detail}"))
            }
            TransferError::SecretStore { reference, detail } => {
                Self::with_detail("bundleSecretStore", format!("{reference}: {detail}"))
            }
        }
    }
}

impl From<SshConfigError> for ScreenFailure {
    fn from(error: SshConfigError) -> Self {
        match error {
            SshConfigError::Missing => Self::of("sshConfigMissing"),
            SshConfigError::Unreadable(detail) => Self::with_detail("sshConfigUnreadable", detail),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 接続の一覧の断りは_種類ごとに符丁と値で渡す() {
        let malformed = ScreenFailure::from(ConnectionsError::Malformed {
            detail: "x".to_owned(),
        });
        assert_eq!(malformed.code, "connectionsMalformed");
        assert_eq!(malformed.detail.as_deref(), Some("x"));

        let version = ScreenFailure::from(ConnectionsError::UnknownVersion { found: 9 });
        assert_eq!(version.code, "connectionsVersion");
        assert_eq!(version.count, Some(9));

        let twice = ScreenFailure::from(ConnectionsError::DuplicateId {
            id: "test-a".to_owned(),
        });
        assert_eq!(twice.code, "duplicateId");
        assert_eq!(twice.id.as_deref(), Some("test-a"));

        assert_eq!(
            ScreenFailure::from(ConnectionsError::EmptyId).code,
            "emptyId"
        );

        let color = ScreenFailure::from(ConnectionsError::UnknownColor {
            id: "test-a".to_owned(),
            color: "neon".to_owned(),
        });
        assert_eq!(color.code, "unknownColor");
        assert_eq!(color.id.as_deref(), Some("test-a"));
        assert_eq!(color.detail.as_deref(), Some("neon"));

        let tag = ScreenFailure::from(ConnectionsError::TagTooLong {
            id: "test-a".to_owned(),
            chars: 40,
        });
        assert_eq!(tag.code, "tagTooLong");
        assert_eq!(tag.count, Some(40));
        assert_eq!(tag.limit, count(CONNECTION_TAG_MAX_CHARS));

        let io = ScreenFailure::from(ConnectionsError::Io {
            detail: "x".to_owned(),
        });
        assert_eq!(io.code, "connectionsIo");
        assert_eq!(io.detail.as_deref(), Some("x"));

        assert_eq!(
            ScreenFailure::from(ConnectionsError::NoConfigDirectory).code,
            "noConfigDir"
        );
    }

    /// Issue #38 の例。英語の画面で保存に失敗すると、日本語の文が出ていました。
    #[test]
    fn 接続の一覧の断りに_日本語の文を載せない() {
        let sent = serde_json::to_string(&ScreenFailure::from(ConnectionsError::DuplicateId {
            id: "test-a".to_owned(),
        }))
        .unwrap();

        assert!(!sent.contains("重複"), "{sent}");
    }

    #[test]
    fn 資格情報ストアの断りは_ストアの言い分を詳細に入れる() {
        let store = ScreenFailure::from(SecretError::Store("x".to_owned()));
        assert_eq!(store.code, "secretStore");
        assert_eq!(store.detail.as_deref(), Some("x"));

        let missing = ScreenFailure::from(SecretError::NotFound {
            reference: "password:test-a".to_owned(),
        });
        assert_eq!(missing.code, "secretNotFound");
        assert_eq!(missing.detail.as_deref(), Some("password:test-a"));

        let raw = SecretError::Unsupported.to_string();
        let unsupported = ScreenFailure::from(SecretError::Unsupported);
        assert_eq!(unsupported.code, "other");
        assert_eq!(unsupported.detail.as_deref(), Some(raw.as_str()));
    }

    #[test]
    fn 書き出しと取り込みの断りは_人の次の一手ごとに分ける() {
        let weak = ScreenFailure::from(BundleError::WeakPassphrase);
        assert_eq!(weak.code, "bundleWeakPassphrase");
        assert_eq!(weak.limit, count(MIN_PASSPHRASE_LEN));

        assert_eq!(
            ScreenFailure::from(BundleError::IncorrectPassphrase).code,
            "bundleWrongPassphrase"
        );
        assert_eq!(
            ScreenFailure::from(BundleError::Corrupt).code,
            "bundleCorrupt"
        );

        let version = ScreenFailure::from(BundleError::UnsupportedVersion(7));
        assert_eq!(version.code, "bundleVersion");
        assert_eq!(version.count, Some(7));

        let io = BundleError::Io(std::io::Error::other("x"));
        let raw = io.to_string();
        let sent = ScreenFailure::from(io);
        assert_eq!(sent.code, "other");
        assert_eq!(sent.detail.as_deref(), Some(raw.as_str()));
    }

    #[test]
    fn 秘密を運べなかったときは_参照名と理由を詳細に入れる() {
        let unknown = ScreenFailure::from(TransferError::UnknownConnection {
            id: "test-a".to_owned(),
        });
        assert_eq!(unknown.code, "unknownConnection");
        assert_eq!(unknown.id.as_deref(), Some("test-a"));

        let missing = ScreenFailure::from(TransferError::SecretMissing {
            reference: "password:test-a".to_owned(),
            detail: "x".to_owned(),
        });
        assert_eq!(missing.code, "bundleSecretMissing");
        assert_eq!(missing.detail.as_deref(), Some("password:test-a: x"));

        let store = ScreenFailure::from(TransferError::SecretStore {
            reference: "password:test-a".to_owned(),
            detail: "x".to_owned(),
        });
        assert_eq!(store.code, "bundleSecretStore");
        assert_eq!(store.detail.as_deref(), Some("password:test-a: x"));
    }

    #[test]
    fn ssh_の設定を読めない理由は_無いのか読めないのかを分ける() {
        let missing = ScreenFailure::from(SshConfigError::Missing);
        assert_eq!(missing.code, "sshConfigMissing");
        // 元の文には AI に向けた書き方（強調の記号）がある。**文にも詳細にも入れない。**
        assert_eq!(missing.detail, None);

        let sent = ScreenFailure::from(SshConfigError::Unreadable("x".to_owned()));
        assert_eq!(sent.code, "sshConfigUnreadable");
        assert_eq!(sent.detail.as_deref(), Some("x"));
    }

    #[test]
    fn 命令の側で決めた断りも_同じ形で渡す() {
        assert_eq!(
            ScreenFailure::bundle_nothing_chosen().code,
            "bundleNothingChosen"
        );
        assert_eq!(ScreenFailure::remote_not_started().code, "remoteNotStarted");
        assert_eq!(
            ScreenFailure::remote_code_mismatch().code,
            "remoteCodeMismatch"
        );
        assert_eq!(
            ScreenFailure::grant_needs_connection().code,
            "grantNeedsConnection"
        );
        assert_eq!(ScreenFailure::grant_too_short().code, "grantTooShort");
        assert_eq!(
            ScreenFailure::check_proposal_gone().code,
            "checkProposalGone"
        );
        assert_eq!(ScreenFailure::mcp_not_running().code, "mcpNotRunning");

        let changed = ScreenFailure::check_proposal_changed("disk");
        assert_eq!(changed.code, "checkProposalChanged");
        assert_eq!(changed.id.as_deref(), Some("disk"));

        let exists = ScreenFailure::operation_exists("restart-app", "/x/operations.toml");
        assert_eq!(exists.code, "operationExists");
        assert_eq!(exists.id.as_deref(), Some("restart-app"));
        assert_eq!(exists.path.as_deref(), Some("/x/operations.toml"));

        for (sent, code) in [
            (ScreenFailure::bundle_unreadable("x"), "bundleUnreadable"),
            (ScreenFailure::export_failed("x"), "exportFailed"),
            (ScreenFailure::setting_unsaved("x"), "settingUnsaved"),
            (ScreenFailure::journal_unreadable("x"), "journalUnreadable"),
            (ScreenFailure::unmapped("x"), "other"),
        ] {
            assert_eq!(sent.code, code);
            assert_eq!(sent.detail.as_deref(), Some("x"), "{code}");
        }
    }

    /// 英語の画面で「今後も許可」を sudo のパスワード抜きで押すと、日本語の文が「詳細」に出るだけでした。
    #[test]
    fn パスワード抜きの今後も許可は_入れてから押すよう伝える() {
        let refused = || EngineError::BadArgument("sudo のパスワードを入れてから".to_owned());

        let needed = ScreenFailure::from_standing_answer(refused(), true);
        assert_eq!(needed.code, "sudoPasswordNeeded");
        // 画面の文がすべてを言うので、日本語の元の文は載せない。
        assert_eq!(needed.detail, None);

        // **パスワードを待っていない問いの断りは、言い換えない。**
        let other = ScreenFailure::from_standing_answer(refused(), false);
        assert_eq!(other.code, "other");

        // **値の断り以外も、言い換えない。**
        let human_only =
            ScreenFailure::from_standing_answer(EngineError::ConsoleApprovalNeeded, true);
        assert_eq!(human_only.code, "other");
        let gone = ScreenFailure::from_standing_answer(EngineError::NotConnected, true);
        assert_eq!(gone.code, "notConnected");
    }

    /// 足したあとの一覧が読めない形になるときは、書かずに断ります。その断りも `other` に落ちていました。
    #[test]
    fn 足すと読めなくなる一覧は_どのファイルかと理由を添えて断る() {
        let broken = || EngineError::BadArgument("TOML parse error at line 3".to_owned());

        let operations = ScreenFailure::from_operation_register(broken(), "/x/operations.toml");
        assert_eq!(operations.code, "operationsUnparsable");
        assert_eq!(operations.path.as_deref(), Some("/x/operations.toml"));
        assert_eq!(
            operations.detail.as_deref(),
            Some("TOML parse error at line 3")
        );

        let checks = ScreenFailure::from_check_save(broken(), "/x/checks.toml");
        assert_eq!(checks.code, "checksUnparsable");
        assert_eq!(checks.path.as_deref(), Some("/x/checks.toml"));
        assert_eq!(checks.detail.as_deref(), Some("TOML parse error at line 3"));
    }

    #[test]
    fn 一覧へ足すときのほかの断りは_今までの符丁のまま() {
        let unreadable = ScreenFailure::from_operation_register(
            EngineError::Allowlist("x".to_owned()),
            "/x/operations.toml",
        );
        assert_eq!(unreadable.code, "allowlistUnreadable");
        assert_eq!(unreadable.path, None);

        let unwritable =
            ScreenFailure::from_check_save(EngineError::Checks("x".to_owned()), "/x/checks.toml");
        assert_eq!(unwritable.code, "checksUnreadable");
        assert_eq!(unwritable.path, None);
    }

    #[test]
    fn 手元の失敗は_上げるときは読めない_落とすときは書けないと言う() {
        use sshboard_engine::SshError;
        let local = || ScreenFailure::from(EngineError::Local("x".to_owned()));

        let up = local().reading_local("/home/me/a.txt");
        assert_eq!(up.code, "localUnreadable");
        assert_eq!(up.path.as_deref(), Some("/home/me/a.txt"));
        assert_eq!(up.detail.as_deref(), Some("x"));

        let down = local().writing_local("/home/me/a.txt");
        assert_eq!(down.code, "localUnwritable");
        assert_eq!(down.path.as_deref(), Some("/home/me/a.txt"));
        assert_eq!(down.detail.as_deref(), Some("x"));

        // **サーバーの側の断りは、言い換えない。**
        let server = ScreenFailure::from(EngineError::Ssh(SshError::NoSuchPath(
            "/srv/app/a.txt".to_owned(),
        )))
        .writing_local("/home/me/a.txt");
        assert_eq!(server.code, "noSuchPath");
        assert_eq!(server.path.as_deref(), Some("/srv/app/a.txt"));
    }
}
