//! **GUI と MCP が共有する 1 つの実行体**（PRD §4-1）。
//!
//! ファイル面も端末面も MCP も、**ここを通ります**。
//! ここを迂回した経路を作った瞬間、「裏で見えない SSH セッション」が生まれます。
//! それがこの製品で**最大の危険**です。
//!
//! - 接続は**複数持てます。ただし 1 本残らず画面に出ます**（D25）。
//! - どの操作も、まず帯へ出て、画面が受け取ってから走ります（D16）。
//! - AI の書き込みは接続ごとの囲いの中だけ（D22）。人は制限しません（PRD §3）。
//! - **手元へ落とす側**（`download_file`）に囲いはかかりません。守る相手が
//!   サーバーではなく手元なので、**黙って上書きしない**ことで守ります。

mod checks;
mod console;
mod console_grant;
mod engine;
mod error;
mod local_guard;
mod named;
mod open;
mod saved_login;
/// 端末を**番号で**持つ入れ物と、誰が握るかの規則（D29 / D42 / D60）。
///
/// **規則だけを分けてあります。**SSH を要らないので、
/// **サーバーが無くても確かめられます**（D29 の「人の解除が常に勝つ」は
/// 繋がっていなくても成り立つ話です）。
pub mod transfers;

/// 用途別ツールが打つコマンド（D3）。
///
/// **AI はコマンドを組み立てません。**組み立てるのはここで、
/// 引数は例外なく囲われます（`tests/probes.rs` が見張っています）。
pub mod probes;

pub use checks::{moved_since, CheckReport, StepReport};
pub use console::{ConsoleFacts, PER_CONNECTION_LIMIT};
pub use console_grant::{GrantFacts, GrantScope, MAX_CONSOLE_GRANT};
pub use engine::{
    Answered, ConsoleOpened, Engine, HostKeyAsk, OnConflict, OnScreen, OperationAsk,
    OperationProposal, StandingAllowance,
};
pub use engine::{
    AwayLoginPreview, LoginApproval, LoginApprovedBy, LoginTarget, LoginTargetKind, LoginUseAsk,
    LoginUsed,
};
pub use engine::{ClosedConnection, FenceLinks, OperationAnswer, RemotePurpose, MAX_FENCE_LINKS};
pub use error::EngineError;
pub use open::{Opened, WriteAccess};
pub use saved_login::{LoginRefusal, LoginSecret, SavedLogins, VaultLogins};
pub use transfers::{Direction, Outcome, Transfer, Transfers};

/// 人の画面の転送の見張り（進み具合と取り消し）と、その終わり方。
pub use sshboard_ssh::{CancelFlag, Moved, TransferWatch};
pub use sshboard_ssh::{DirEntry, FileFacts, Landing, LinkLanding, Ran, SshError};

/// **AI が呼べるコマンドの許可リスト**（D3）。
///
/// 画面も MCP もここから使います。`run_command(cmd)` を作らない代わりに、
/// **人が書いた一覧の識別子だけ**を AI に渡させます。**既定は空です。**
pub use sshboard_readonly::{Allowlist, AllowlistError, ReadonlyCommand};

/// 鍵の形式を**中身で**見分ける口（D28）。
///
/// 画面もここから使います。**拡張子で判定する実装を 2 つ持たない**ため
/// （持っていたときに、実際に食い違って人を要らない作業へ送りました）。
pub use sshboard_ssh::{inspect_key, KeyFacts, KeyFormat, KeyVerdict};
