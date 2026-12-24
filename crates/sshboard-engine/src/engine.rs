//! 開いているものを**全部**持ち、すべての操作をここへ集める（D25）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_connections::{
    drift_note, drifted, elevated, sudo_is_unavailable, sudo_needs_become, sudo_refused_password,
    ConnectionEntry, Connections, Elevation,
};
use sshboard_credentials::SecretStore;
use sshboard_diag::{Diagnostics, Stage};
use sshboard_readonly::{Allowlist, Operations, ReadonlyCommand, Refusals};
use sshboard_ssh::{
    inspect_key, Auth, DirEntry, FileFacts, KeyFacts, KeyFormat, KeyVerdict, Ran, SshSession,
    Target, WriteScope,
};
use sshboard_stream::OutputStream;
use tokio::sync::{mpsc, watch, Mutex};
// **`tokio` の時計を使う。**`std` のものだと、テストで時間を進められない
// （`tokio::time::pause` が効かず、**上限も札の寿命も確かめようがない**）。
use tokio::time::{Duration, Instant};
use zeroize::Zeroizing;

use crate::console::{Ambiguous, ConsoleFacts, ConsoleRequest, Consoles};
use crate::console_grant::{ConsoleGrant, GrantFacts, GrantScope, MAX_CONSOLE_GRANT};
use crate::error::EngineError;
use crate::open::{Opened, WriteAccess};
use crate::transfers::{Direction, Outcome, Transfer, Transfers};

/// 尋ねたら、人が押すまでその場で待つ（2026-12-02）。
mod answers;
mod closed;
/// 許可ディレクトリの中のリンクと、その着く先（設定の画面）。
mod fence_links;
pub use answers::OperationAnswer;
pub use closed::ClosedConnection;
pub use fence_links::{FenceLinks, MAX_FENCE_LINKS};
pub use remote::RemotePurpose;
pub use saved_login::{
    AwayLoginPreview, LoginApproval, LoginApprovedBy, LoginTarget, LoginTargetKind, LoginUseAsk,
    LoginUsed,
};
mod asking;
/// 端末を番号で指す口（握りを取り返す・窓の大きさ）。
mod by_id;
mod human_transfer;
mod remote;
mod saved_login;
mod saved_login_guard;

/// OS ストアの区分名。**接続一覧には参照名しか置かない**（D11）。
const KEYRING_SERVICE: &str = "sshboard";

struct Live {
    session: Arc<SshSession>,
    opened: Opened,
    /// **この接続での権限の上げ方**（D48 / Issue #19）。
    ///
    /// 繋いだときの値を持ちます。**接続中に `connections.toml` を書き換えても
    /// 効きません** —— 効くと、人が画面で見ている状態と食い違います。
    elevation: Elevation,
}

/// **画面にいま見えている端末**（PRD §4-0 の「同じ視点」・2026-10-07）。
///
/// 人は 2 枚を目で見比べて作業します。**AI がそれを知らないと、
/// 「人が見ていない面で打つ」が起こり得ます**（D29 の前提が崩れます）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnScreen {
    /// 並んで見えている端末の番号。**空のこともあります** ——
    /// 人が別のタブ（ファイル・接続・記録）を見ているとき。
    pub shown: Vec<u64>,
    /// **打鍵が行く面。**見えていても、打つ先は 1 つです。
    pub typing_into: Option<u64>,
}

/// 端末を開いたときに、**新しく立てたのか、受け取ったのか**（Issue #21）。
///
/// **黙って別のシェルになるのが一番危ない**ので、呼んだ側へ返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleOpened {
    /// 新しいシェルを立てた。**それまでの `su` も環境変数も引き継がれません。**
    Fresh,
    /// 既にあるシェルを受け取った。**そのまま続きから打てます。**
    TookOver,
}

/// 開いているもの全部と、いま操作の宛先になっているもの。
///
/// **1 本残らずここに入ります**（D25）。裏に持つ場所はありません。
#[derive(Default)]
struct Held {
    /// 識別子で引く。**並びが毎回変わるとタブが踊る**ので BTreeMap。
    live: BTreeMap<String, Live>,
    /// いまの宛先。**閉じたら次の 1 本へ移る**（宛先が無いまま開いている、を作らない）。
    active: Option<String>,
    /// **この起動で開いた回数**（Issue #8）。
    ///
    /// `0` なら、**この起動では一度も繋いでいません** ——
    /// つまり人が見ていた「繋がっている画面」は、**別の起動のもの**です。
    /// これが分かるだけで、原因の半分が消えます。
    opened_total: u64,
    /// **最後に閉じたものと、閉じた側**（Issue #8）。
    ///
    /// #8 で消せていない問いが「**AI 側から何か操作していましたか**」でした。
    /// **人に思い出してもらう質問にしない。**ここが答えます。
    last_closed: Option<(String, Actor)>,
    /// **接続ごとの、最後に切れたとき**（2026-12-07）。網が切ったものも入ります。
    closed: BTreeMap<String, closed::ClosedConnection>,
}

/// **待った結果**（2026-09-24）。
///
/// **3 つを型で分けます。**同じ顔にすると、AI が取り違えます ——
/// 「断られた」なら諦めるべきで、「まだ」なら待ち直してよく、
/// 「そもそも立っていない」なら**待つこと自体が誤り**です。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Answered {
    /// **問いが 1 つも立っていない。**待たずにすぐ返ります ——
    /// 立っていない問いを待つと、AI は黙って固まります。
    NothingPending,
    /// **人が答えた。**何が答えられ、何がまだ残っているか。
    ///
    /// **答えの中身（許したか断ったか）はここに入れません。**
    /// それは `pending_status` と、その操作の結果が持っています。
    /// ここが言うのは「**動いた**」だけです。
    Answered {
        answered: Vec<String>,
        waiting: Vec<String>,
    },
    /// **時間切れ。**まだ答えられていません。**断られたのとは別**です。
    StillWaiting { waiting: Vec<String> },
}

/// **人にホスト鍵を確かめてもらっている**（Issue #24）。
///
/// パスフレーズ待ちと**同じ型で表せません。**指紋が要るからです ——
/// 人は「この指紋で登録しますか」に答えるのであって、識別子だけでは答えられません。
///
/// **表せないものは、言えません。**この型が無かったので、
/// ホスト鍵で止まっているのに「パスフレーズ待ち」と言い続けていました。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct HostKeyAsk {
    pub id: String,
    pub algorithm: String,
    pub fingerprint: String,
    /// 登録済みの指紋。**あるのに食い違っているなら、すり替えの疑い。**
    pub expected: Option<String>,
}

/// **AI が走らせたい操作**。人が答えるまで残り、**画面にそのまま出ます。**
///
/// **秘密は持ちません。**画面に出るものへ秘密を載せたら、
/// 巻き戻し（D40）にも残ります。持つのは「聞く必要があるか」だけです。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OperationAsk {
    /// 人が `operations.toml` へ書いた識別子。
    pub id: String,
    /// **実際に打つ文字列**（上げ方を当てはめたあとの形）。
    ///
    /// 当てはめる前を見せると、**人は `sudo -S` が付くことを知らないまま
    /// パスワードを求められます。**打つものをそのまま見せます。
    pub runs: String,
    /// **人がその場でパスワードを入れる必要があるか**（D48）。
    pub needs_secret: bool,
    /// **どの接続で走るか**（識別子だけ・Windows 実機 2026-10-26）。
    ///
    /// 操作は「いま宛先の接続」で走ります。2 本開いていると、人は**どちらで**
    /// 許すのかが分からず、診断からも割れませんでした。
    pub connection: String,
    /// **誰が走らせようとして立った問いか**（2026-11-30）。
    ///
    /// AI が取り下げてよいのは、自分が立てた問いだけです。人が自分で押して
    /// パスワード待ちになっている問いを、AI が消してはいけません。画面へは出しません。
    #[serde(skip)]
    pub asked_by: Actor,
}

/// **「今後も許可」**（D47 の 4 を改めた・2026-10-26）。**操作 id × 接続**ごと。
///
/// 切れるのは、人が一覧から外したとき・アプリを終えたとき（**保存しません**）・
/// ［AI を止める］。**パスワードの要る操作には付けません**（D48）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingAllowance {
    pub operation: String,
    pub connection: String,
}

/// **AI が「これを足してよいか」と出す提案**（実運用の報告・2026-10-23）。
///
/// ## なぜ要るか
///
/// 本番で、調べるところは sshboard で完結したのに、直す段で止まりました ——
/// `operations.toml` が空で、**人は書く場所を探して見つけられず、
/// 操作は画面の外で行われ、記録も残りませんでした。**
///
/// `run_command` を作らない決定（D3）が守ろうとしたもの
/// 「**人の見ていない所で終わらせない**」が、まさに裏返った形です。
///
/// ## これは `run_command` ではありません
///
/// **AI はこのファイルを書きません。**出すのは提案（ただのデータ）だけで、
/// **書くのは画面（GUI）**です（D22 / D27 —— AI に手元へ書く口は作らない）。
///
/// そして **登録と実行は別の行為**です。登録しても走りません ——
/// 走るときは既存の承認の問いを通ります（D42）。
/// **1 回の押下にまとめたら、それは手順を増やした `run_command` です。**
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OperationProposal {
    /// AI が渡したい識別子。
    pub id: String,
    /// **実際に打つ文字列。**人はこれを 1 文字も省略せずに読みます。
    pub run: String,
    /// なぜ要るのか。**人が読んで判断するための説明。**
    pub description: String,
    /// 1 時間あたりの上限。**上限の無い操作は登録できません。**
    pub max_per_hour: u32,
}

/// **押されたまま忘れられた許可を、いつまでも持たない**（D48）。
///
/// 人が［許可］を押したのに AI が呼び返してこないことは在ります
/// （会話が途切れる・別の話に移る）。そのとき**パスワードを抱えた札が
/// 残り続ける**のは、保存しないと決めた意味を薄めます。
///
/// 5 分は、AI が呼び返すのに要る時間（普通は数秒）より十分長く、
/// **人が席を立つ時間より短い**ところで採りました。
const APPROVAL_LIVES_FOR: Duration = Duration::from_secs(5 * 60);

/// **回数の上限を数える窓**（`max_per_hour`）。
const CEILING_WINDOW: Duration = Duration::from_secs(60 * 60);

/// `operations.toml` に足す 1 本の文字列。**出先で人が読む全文も、これそのもの**です
/// （読んだものと書くものを 2 つにしない）。
pub(crate) fn operation_block(proposal: &OperationProposal, remote: bool) -> String {
    let remote = if remote { "remote = true\n" } else { "" };
    format!(
        "[[operation]]\nid = {:?}\nrun = {:?}\ndescription = {:?}\nmax_per_hour = {}\n{remote}",
        proposal.id, proposal.run, proposal.description, proposal.max_per_hour
    )
}

/// 許可に添えられたパスワードが、どこから来たか。
enum SecretFrom<'a> {
    /// 人が、画面の欄にその場で打った。
    Person,
    /// AI の頼みで、人が確かめて、保存した項目から使った。
    SavedLogin { title: &'a str },
}

/// 人が出した許可 1 枚。**使い切りです。**
struct Approval {
    id: String,
    /// **人が許した接続。**許したあとで宛先が移っても、移った先では使いません。
    connection: String,
    /// **人が見て許した、実際に打つ文字列。**`{file}` の操作では渡すパスで変わるので、
    /// 見せたものと違うものを、この札で走らせません。
    runs: String,
    /// いつ押されたか。**古い札を捨てるため**（[`APPROVAL_LIVES_FOR`]）。
    at: Instant,
    /// 人がその場で入れたもの（D48）。**保存しません。**
    ///
    /// **札と一緒に消えます** —— 残ると、人が見ていない間に何度でも上がれます。
    /// 消えるときに、メモリの上の控えを 0 で埋めます。
    secret: Option<Zeroizing<String>>,
}

/// **すべての操作が通る 1 か所**（PRD §4-1）。
pub struct Engine {
    band: Band,
    /// 何が起きたかの記録。**GUI と MCP で同じ 1 つを見る。**
    /// 片方にしか出ない失敗を作らない。
    diag: Diagnostics,
    /// **まだ 1 本も繋がっていない間の出力**（D60）。
    ///
    /// 繋がったら、出力は**接続ごと**（`streams`）へ移ります。
    /// ここを残すのは、**繋ぐ前にも画面と MCP が読む口を持てる**ようにするため。
    stream: Arc<OutputStream>,
    /// **接続ごとの出力**（D60・2026-10-02）。
    ///
    /// **なぜ分けたか**: 端末が接続ごとに持てるようになったので、口を 1 本に
    /// したままだと、**2 台のサーバーの出力が区切り無しに 1 本へ混ざります。**
    /// 混ざったものは人も AI も読めません。
    ///
    /// 鍵は**接続の識別子**（ホスト名は持たない・CLAUDE.md 禁止事項 4）。
    streams: Mutex<std::collections::HashMap<String, Arc<OutputStream>>>,
    connections_path: PathBuf,
    held: Mutex<Held>,
    /// 端末の 1 本と、握っている側（D29）。
    console: Mutex<Consoles>,
    /// 誰が握っているかを配る。**画面が知らないまま AI が打っている、を作らない。**
    console_changed: watch::Sender<Option<Actor>>,
    /// **シェルが自分で終わった端末**の知らせ（2026-10-26）。印はその端末だけの出力。
    /// 受け取って閉じるのは [`Engine::run_console_reaper`]。
    console_ended: mpsc::UnboundedSender<Arc<OutputStream>>,
    console_ended_rx: Mutex<Option<mpsc::UnboundedReceiver<Arc<OutputStream>>>>,
    /// **画面にいま何が見えているか**（PRD §4-0 の「同じ視点」・2026-10-07）。
    ///
    /// **画面が言うまでは `None`。**「分からない」と「見えていない」を分けます ——
    /// 混ぜると、**画面の無い所（ヘッドレスの MCP）で「人は見ていません」と
    /// 言い切る**ことになり、それは嘘です。
    ///
    /// これが無かった間、`list_consoles` の `personIsLookingAtIt` は
    /// **「宛先の接続かどうか」**で答えていました。同じサーバに 2 枚開くと
    /// **両方 true** になり、タブに隠れた 3 枚目も true でした。
    screen: Mutex<Option<OnScreen>>,
    /// **開いている端末ぜんぶの変化**を配る（D60 の分割）。
    ///
    /// 握っている側だけでは、**画面は「何枚描けばよいか」が分かりません。**
    /// 同じ接続に 2 本開いた日に、片方が画面に出ないと
    /// 「AI からは見えて人からは見えない端末」ができます（D29 を壊します）。
    consoles_changed: watch::Sender<Vec<ConsoleFacts>>,
    /// **AI からの頼みを画面へ押し出す**（D42）。
    /// 出せない問いは、無いのと同じです。
    console_request_changed: watch::Sender<Option<Actor>>,
    /// **AI が走らせたい操作**（D45 / D47）。人が答えるまで残ります。
    ///
    /// 持つのは**識別子と、実際に打つ文字列**だけ。人が「何が走るのか」を
    /// 読んでから答えられるようにするためです。
    operation_request: watch::Sender<Option<OperationAsk>>,
    /// **AI が出した提案**（実運用の報告・2026-10-23）。登録は人がします。
    operation_proposal: watch::Sender<Option<OperationProposal>>,
    /// **誰が何を動かしたか**（UI 案・2 枚目「転送」）。
    ///
    /// 帯には 1 行の文字列として出ていましたが、**構造として持っていなかった**ので
    /// 画面に列を出せませんでした。柵の外へ書こうとして断られたことも、
    /// 帯の 1 行に埋もれていました。
    transfers: Mutex<Transfers>,
    transfer_feed: watch::Sender<Option<Transfer>>,
    /// **人が出した許可の札**（未使用のもの）。走るときに 1 枚取り出して消えます。
    ///
    /// **走った回数と同じ入れ物にしません。**同じにしていたせいで、
    /// **`max_per_hour` が一度も効いていませんでした** ——
    /// 札は走るときに消えるので、走った回数が 1 件も残らなかったからです。
    operation_approvals: Mutex<Vec<Approval>>,
    /// **今後も許可**している操作（保存しない・D47 改）。
    standing: Mutex<Vec<StandingAllowance>>,
    /// **出先の許可（6 桁）**の種と、使った数字・続けて違った回数（2026-12-04）。
    remote: Mutex<remote::RemoteGate>,
    /// **パスワード管理の入れ物**（アプリが起動のときに繋ぎます。繋がれていなければ使えません）。
    logins: std::sync::OnceLock<Arc<dyn crate::saved_login::SavedLogins>>,
    /// **AI が保存したパスワードを使いたいと言っている。**人が答えるまで、画面に出ます。
    login_use_request: watch::Sender<Option<saved_login::LoginUseAsk>>,
    /// その問いを待っている呼びへの、答えの渡し口。
    login_use_answer: Mutex<Option<tokio::sync::oneshot::Sender<bool>>>,
    /// 問いの番号のもと。**減りません**（前の問いへの答えを、あとの問いに当てないため）。
    login_ask_seq: std::sync::atomic::AtomicU64,
    /// 人が断った頼みの覚え（すぐ出し直させない）。
    login_declines: Mutex<saved_login_guard::DeclineMemory>,
    /// **最後に人が答えた操作の問い**（2026-12-07）。許可か拒否かを、あとから読むため。
    last_answer: Mutex<Option<answers::Answered>>,
    /// **人が 1 回入れた sudo のパスワード**（接続ごと・2026-11-16）。
    ///
    /// 毎回入れさせると、人が AI に任せる意味がありません（オーナーの指摘）。
    /// **ディスクには書きません。**アプリを終える・［AI を止める］・
    /// sudo に断られた、のどれかで消えます。
    sudo_secrets: Mutex<std::collections::HashMap<String, String>>,
    /// **期限付きの端末の許可**（保存しない・2026-11-16）。同時に 1 件だけ。
    console_grant: Mutex<Option<ConsoleGrant>>,
    /// 許可が出た・外れたことを配る。**出ている許可を、人が忘れないように**画面へ出し続けます。
    console_grant_changed: watch::Sender<Option<GrantFacts>>,
    /// **実際に走った記録。**`max_per_hour` を数えるのはこちら。
    ///
    /// **走ったものだけ**が入ります。許可しただけでは増えません
    /// （許して、やっぱりやめた分を数に入れない）。
    operation_runs: Mutex<Vec<(String, Instant)>>,
    /// **点検の前回の結果**（D72・保存しない）。
    checks: crate::checks::CheckMemory,
    /// **AI が繋ごうとして、パスフレーズで止まった接続**（Issue #13）。
    ///
    /// 識別子だけを持ちます。**パスフレーズ本体はここへ来ません**（D14）——
    /// 人が入れた値は、人の経路（`connect`）へ直接渡ります。
    passphrase_request: watch::Sender<Option<String>>,
    /// **人にホスト鍵を確かめてもらっている接続**（Issue #24）。
    ///
    /// パスフレーズ待ちと**別に持ちます。**同じ枠に入れると、
    /// **どちらを待っているのか言えません**（実際に言えませんでした）。
    host_key_request: watch::Sender<Option<HostKeyAsk>>,
    /// 開いているものが変わったことを配る。**画面が知らないまま繋がっている、を作らない。**
    changed: watch::Sender<Vec<Opened>>,
}

impl Engine {
    pub fn new(band: Band, stream: Arc<OutputStream>, connections_path: PathBuf) -> Self {
        Self::with_diagnostics(band, stream, connections_path, Diagnostics::new())
    }

    pub fn with_diagnostics(
        band: Band,
        stream: Arc<OutputStream>,
        connections_path: PathBuf,
        diag: Diagnostics,
    ) -> Self {
        let (changed, _) = watch::channel(Vec::new());
        let (console_changed, _) = watch::channel(None);
        let (console_ended, console_ended_rx) = mpsc::unbounded_channel();
        let (consoles_changed, _) = watch::channel(Vec::new());
        let (console_request_changed, _) = watch::channel(None);
        let (passphrase_request, _) = watch::channel(None);
        let (host_key_request, _) = watch::channel(None);
        let (operation_request, _) = watch::channel(None);
        let (operation_proposal, _) = watch::channel(None);
        let (transfer_feed, _) = watch::channel(None);
        let (console_grant_changed, _) = watch::channel(None);
        let (login_use_request, _) = watch::channel(None);
        Self {
            band,
            diag,
            stream,
            streams: Mutex::new(std::collections::HashMap::new()),
            connections_path,
            held: Mutex::new(Held::default()),
            console: Mutex::new(Consoles::default()),
            console_changed,
            console_ended,
            console_ended_rx: Mutex::new(Some(console_ended_rx)),
            screen: Mutex::new(None),
            consoles_changed,
            console_request_changed,
            passphrase_request,
            host_key_request,
            operation_request,
            operation_proposal,
            transfers: Mutex::new(Transfers::new()),
            transfer_feed,
            operation_approvals: Mutex::new(Vec::new()),
            standing: Mutex::new(Vec::new()),
            remote: Mutex::new(remote::RemoteGate::default()),
            logins: std::sync::OnceLock::new(),
            login_use_request,
            login_use_answer: Mutex::new(None),
            login_ask_seq: std::sync::atomic::AtomicU64::new(0),
            login_declines: Mutex::new(saved_login_guard::DeclineMemory::default()),
            last_answer: Mutex::new(None),
            sudo_secrets: Mutex::new(std::collections::HashMap::new()),
            console_grant: Mutex::new(None),
            console_grant_changed,
            operation_runs: Mutex::new(Vec::new()),
            checks: crate::checks::CheckMemory::default(),
            changed,
        }
    }

    /// 開いているものの変化を受け取る口。**全部の一覧が流れます。**
    pub fn subscribe(&self) -> watch::Receiver<Vec<Opened>> {
        self.changed.subscribe()
    }

    /// 開いているもの全部。**タブに出すのはこれ**（D25）。
    pub async fn open_connections(&self) -> Vec<Opened> {
        self.drop_dead().await;
        self.sync_write_scopes().await;
        let held = self.held.lock().await;
        held.live.values().map(|l| l.opened.clone()).collect()
    }

    /// いま操作の宛先になっているもの。
    pub async fn active(&self) -> Option<Opened> {
        self.drop_dead().await;
        self.sync_write_scopes().await;
        let held = self.held.lock().await;
        held.active
            .as_ref()
            .and_then(|id| held.live.get(id))
            .map(|l| l.opened.clone())
    }

    /// **名指しした接続で動かす**（2026-11-11）。AI の道具はこの中で動かします。
    ///
    /// 中では、宛先を引く所がすべて `id` を使います。**人がタブを押しても動きません。**
    /// `id` が開いていなければ、中の操作が「開いていない」で断られます。
    pub async fn on<F: std::future::Future>(&self, id: &str, fut: F) -> F::Output {
        crate::named::scoped(id, fut).await
    }

    /// いま操作が向かう接続の識別子。**名指しがあればそれ、無ければ画面の宛先。**
    pub(crate) async fn target_id(&self) -> Option<String> {
        if let Some(id) = crate::named::current() {
            return Some(id);
        }
        self.held.lock().await.active.clone()
    }

    /// 宛先を変える。**開いていないものは指定できない。**
    ///
    /// **断り方を `NotConnected` と分けています**（Issue #8）。
    /// 画面がタブを押してここへ来たのに開いていないなら、
    /// **画面が持っている一覧が実態とずれている**ということで、
    /// 「接続を開いてください」は的外れな案内になります。
    pub async fn focus(&self, id: &str) -> Result<Opened, EngineError> {
        let mut held = self.held.lock().await;
        let Some(live) = held.live.get(id) else {
            let open = held.live.keys().cloned().collect::<Vec<_>>().join(" , ");
            drop(held);
            self.diag.error(
                Stage::Registry,
                Some(id),
                format!("開いていない接続を宛先にしようとしました（開いているもの: {open}）"),
                "画面の一覧が実態とずれています。この行をそのまま貼って報告してください（Issue #8）",
            );
            return Err(EngineError::NotOpen { id: id.to_owned() });
        };
        let opened = live.opened.clone();
        held.active = Some(id.to_owned());
        let all = held.live.values().map(|l| l.opened.clone()).collect();
        drop(held);
        let _ = self.changed.send_replace(all);
        Ok(opened)
    }

    /// **いま、どの接続がパスフレーズ待ちか**（Issue #13）。
    ///
    /// 画面はこれを見て問いを出します。**識別子だけ**です（PRD §8）。
    pub fn passphrase_request(&self) -> Option<String> {
        self.passphrase_request.borrow().clone()
    }

    /// 頼みの変化を受け取る口。**押し出さないと、人は気づけません。**
    pub fn subscribe_passphrase_request(&self) -> watch::Receiver<Option<String>> {
        self.passphrase_request.subscribe()
    }

    /// 問いを畳む。**人が入れたときも、断ったときも通ります。**
    pub fn clear_passphrase_request(&self) {
        self.passphrase_request.send_replace(None);
    }

    /// **いま、どの接続がホスト鍵の確認待ちか**（Issue #24）。
    pub fn host_key_request(&self) -> Option<HostKeyAsk> {
        self.host_key_request.borrow().clone()
    }

    pub fn subscribe_host_key_request(&self) -> watch::Receiver<Option<HostKeyAsk>> {
        self.host_key_request.subscribe()
    }

    /// **人が答えるまで待つ**（2026-09-24）。
    ///
    /// 運用者の指摘 ——
    ///
    /// > **押した時点であなたが検知できないということでしょう。
    /// > ずーっと前から指摘しています。**
    ///
    /// `pending_status` は**聞く**ことしかできません。
    /// **押された瞬間に AI へ何かが届くわけではない**ので、毎回こうなります。
    ///
    /// ```text
    /// AI「押してください」→ 人が押す → **AI は知らない**
    ///                    → 人「押しました」→ AI が確かめる
    /// ```
    ///
    /// **その「押しました」は、人が AI の目の代わりをしている**ということです。
    /// **待てる口が在れば、その往復が消えます。**
    ///
    /// ## 帯へ載せません
    ///
    /// `pending_status` と同じ扱いです。**待っているだけで人の画面に何も出ない**、
    /// が要点 —— 載せると、待つたびに帯が埋まります。
    ///
    /// ## 時間切れと、答えは別物
    ///
    /// **同じ顔にすると、AI は「断られた」と「まだ答えていない」を取り違えます。**
    /// 断られたなら諦めるべきで、まだなら待ち直してよい。**逆をやると害が出ます。**
    pub async fn wait_for_answer(&self, how_long: Duration) -> Answered {
        // **いま立っている問いを数える。**まだ立っていなくても、上限までは待ちます
        // （2026-12-07・別の席から）。前はすぐ返していたので、問いが出る前に呼んだ席は
        // 時間を区切って何度も呼び直していました。上限があるので、黙って固まりはしません。
        let mut standing = self.standing_questions().await;
        let mut ever_asked = !standing.is_empty();

        let mut console = self.console_request_changed.subscribe();
        let mut passphrase = self.passphrase_request.subscribe();
        let mut host_key = self.host_key_request.subscribe();
        let mut operation = self.operation_request.subscribe();
        let mut saved_login = self.login_use_request.subscribe();

        let deadline = tokio::time::Instant::now() + how_long;
        let gave_up = |standing: Vec<String>, ever_asked: bool| {
            if ever_asked {
                Answered::StillWaiting { waiting: standing }
            } else {
                Answered::NothingPending
            }
        };
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return gave_up(standing, ever_asked);
            }
            // **どれかが動いたら見に行く。**どれが動いたかは問いません ——
            // 動いたあとに数え直せば、何が残っているかはそこで分かります。
            let moved = tokio::time::timeout(left, async {
                tokio::select! {
                    _ = console.changed() => {}
                    _ = passphrase.changed() => {}
                    _ = host_key.changed() => {}
                    _ = operation.changed() => {}
                    _ = saved_login.changed() => {}
                }
            })
            .await;
            if moved.is_err() {
                return gave_up(standing, ever_asked);
            }
            let now = self.standing_questions().await;
            // **前に立っていた問いが消えていたら、人が答えたということ。**
            // 増えただけなら（別の問いが立った）、それも含めて待ち続けます。
            let answered: Vec<String> = standing
                .iter()
                .filter(|one| !now.contains(one))
                .cloned()
                .collect();
            if !answered.is_empty() {
                return Answered::Answered {
                    answered,
                    waiting: now,
                };
            }
            ever_asked |= !now.is_empty();
            standing = now;
        }
    }

    /// いま人の答えを待っている問い。**名前だけ**を返します。
    ///
    /// **中身は返しません** —— 指紋も、走る中身も、`pending_status` が持っています。
    /// ここは「**何が待っているか**」だけを数えるためのものです。
    pub async fn standing_questions(&self) -> Vec<String> {
        let mut waiting = Vec::new();
        if self.console_request_changed.borrow().is_some() {
            waiting.push("console".to_owned());
        }
        if self.passphrase_request.borrow().is_some() {
            waiting.push("passphrase".to_owned());
        }
        if self.host_key_request.borrow().is_some() {
            waiting.push("hostKey".to_owned());
        }
        if self.operation_request.borrow().is_some() {
            waiting.push("operation".to_owned());
        }
        if self.login_use_request.borrow().is_some() {
            waiting.push("savedLogin".to_owned());
        }
        waiting
    }

    /// **聞かれたホスト鍵を、人が承認する**（Issue #26）。
    ///
    /// 実機の報告（0.1.13）——
    ///
    /// > **アプリは人の答えを待ち続けるが、人には答える手段が無い**
    ///
    /// #24 で「待ちを型で表せるように」したとき、**見せる所までで止めていました。**
    /// **見えるのに答えられないのは、見えないより悪い**です ——
    /// 人は「反応しない」と読み、同じ操作を繰り返します。
    ///
    /// **指紋は、問いに入っていたものをそのまま書きます。**
    /// ここで取り直すと、**人が見た指紋と、保存する指紋が別物になり得ます**
    /// （その隙にすり替えられたら、承認の意味が消えます）。
    ///
    /// **答えられるのは人だけ**です（D47）。AI に渡すと、
    /// **初めて見るホストを AI が自分で承認できる**ことになります。
    pub async fn trust_host_key(&self, actor: Actor, id: &str) -> Result<(), EngineError> {
        if actor != Actor::Human {
            return Err(EngineError::HumanOnly);
        }
        let asked = self
            .host_key_request
            .borrow()
            .clone()
            .filter(|asked| asked.id == id)
            .ok_or_else(|| EngineError::NoHostKeyAsk(id.to_owned()))?;

        self.save_fingerprint(id, &asked.fingerprint)?;

        self.host_key_request.send_replace(None);
        self.diag.info(
            Stage::HostKey,
            Some(id),
            "人がホスト鍵を承認しました（指紋を登録しました）",
        );
        let _ = self.show(actor, &format!("trust_host_key {id}")).await;
        Ok(())
    }

    /// 指紋を `connections.toml` のその接続へ書く。
    fn save_fingerprint(&self, id: &str, fingerprint: &str) -> Result<(), EngineError> {
        let mut connections = Connections::load_or_empty(&self.connections_path)
            .map_err(|error| EngineError::Connections(error.to_string()))?;
        let entry = connections
            .connections
            .iter_mut()
            .find(|one| one.id == id)
            .ok_or_else(|| EngineError::UnknownConnection(id.to_owned()))?;
        entry.fingerprint = Some(fingerprint.to_owned());
        connections
            .save(&self.connections_path)
            .map_err(|error| EngineError::Connections(error.to_string()))
    }

    /// 人が出した「これから増える接続」の許可が、この接続に効いているか。
    async fn first_key_is_vouched_for(&self, id: &str) -> bool {
        self.console_grant
            .lock()
            .await
            .as_ref()
            .is_some_and(|grant| grant.covers_new(id, Instant::now()))
    }

    /// **聞かれたホスト鍵を、人が断る**（Issue #26）。
    ///
    /// **断るのも答えのうち**です。畳まないと、AI は「まだ待っている」と言い続けます。
    pub async fn refuse_host_key(&self, actor: Actor, id: &str) -> Result<(), EngineError> {
        if actor != Actor::Human {
            return Err(EngineError::HumanOnly);
        }
        let standing = self
            .host_key_request
            .borrow()
            .as_ref()
            .is_some_and(|asked| asked.id == id);
        if !standing {
            return Err(EngineError::NoHostKeyAsk(id.to_owned()));
        }
        self.host_key_request.send_replace(None);
        self.diag.warn(
            Stage::HostKey,
            Some(id),
            "人がホスト鍵を断りました（登録していません）",
        );
        let _ = self.show(actor, &format!("refuse_host_key {id}")).await;
        Ok(())
    }

    /// **この接続について立っている問いを、全部畳む**（Issue #24）。
    ///
    /// **出口の数を数えるのをやめます。**
    ///
    /// これまでは「立てる所」と「畳む所」を手で対応させており、
    /// **`connect` の出口が 7 つあるのに畳む所が 1 つ**でした。
    /// 抜けるのは時間の問題で、実際に抜けました ——
    /// ホスト鍵で弾かれると、**パスフレーズ待ちのまま残り**、
    /// AI は「まだパスフレーズ待ちです」と言い続けました（実機で起きました）。
    ///
    /// **入口で畳んで、その回に分かった待ちだけを立て直します。**
    /// こうすると、**出口がいくつ増えても古い問いは残りません。**
    fn clear_questions_for(&self, id: &str) {
        if self.passphrase_request.borrow().as_deref() == Some(id) {
            self.passphrase_request.send_replace(None);
        }
        let stale = self
            .host_key_request
            .borrow()
            .as_ref()
            .is_some_and(|asked| asked.id == id);
        if stale {
            self.host_key_request.send_replace(None);
        }
    }

    /// **いまの宛先の出力。**画面はこれを描き、`read_stream` はこれを読みます。
    ///
    /// まだ 1 本も繋がっていなければ、繋ぐ前の口を返します。
    pub async fn stream(&self) -> Arc<OutputStream> {
        match self.target_id().await {
            Some(id) => self.stream_for(&id).await,
            None => Arc::clone(&self.stream),
        }
    }

    /// **その接続の出力**（D60）。無ければその場で作ります。
    ///
    /// 作って返すのは、**接続した瞬間と、最初の出力が流れる瞬間の順番を
    /// 気にしなくて済む**ようにするためです（取りこぼしを作らない）。
    pub async fn stream_for(&self, id: &str) -> Arc<OutputStream> {
        let mut streams = self.streams.lock().await;
        Arc::clone(
            streams
                .entry(id.to_owned())
                .or_insert_with(|| Arc::new(OutputStream::new())),
        )
    }

    /// 出力を持っている接続を全部（**開いているものだけ**ではありません）。
    pub async fn streaming_connections(&self) -> Vec<String> {
        let mut all: Vec<String> = self.streams.lock().await.keys().cloned().collect();
        all.sort();
        all
    }

    /// 何が起きたかの記録。**人にも AI にも同じものを見せる。**
    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diag
    }

    /// 接続一覧の置き場所。
    ///
    /// **MCP 側にも同じ場所を使わせるため。**別々に持つと、
    /// 一覧に見えているものと繋ぎに行くものが食い違いうる。
    pub fn connections_path(&self) -> &Path {
        &self.connections_path
    }

    /// 登録済みの接続へ繋ぐ。
    ///
    /// `passphrase` は **人がその場で入れたものだけ**が入ります。
    /// AI の経路からは常に `None` で呼ばれ、鍵に必要なら
    /// [`EngineError::PassphraseNeeded`] で人へ回します（D14）。
    pub async fn connect(
        &self,
        actor: Actor,
        id: &str,
        passphrase: Option<String>,
    ) -> Result<Opened, EngineError> {
        // **まず、この接続について立っている問いを全部畳む**（Issue #24）。
        //
        // **出口を数えるのをやめました。**畳むのを末尾に置いていた頃は、
        // 途中で抜けた分だけ古い問いが残り、**AI が実態と違うことを言い続けました。**
        // ここで畳んでおけば、**この回に分かった待ちだけ**が下で立ちます。
        self.clear_questions_for(id);

        // **同じ相手を二重に開かない。**別の相手は開ける（D25）。
        // ただし**SSH が切れている物は先に外す** —— 外さないと「すでに繋がっています」で行き止まり。
        self.drop_dead().await;
        {
            let held = self.held.lock().await;
            if let Some(open) = held.live.get(id) {
                return Err(EngineError::AlreadyConnected {
                    id: open.opened.id.clone(),
                    name: open.opened.name.clone(),
                });
            }
        }

        let entry = self.entry(id).inspect_err(|error| {
            self.diag.error(
                Stage::Registry,
                Some(id),
                error.to_string(),
                "接続タブで登録するか、識別子を確かめてください",
            );
        })?;
        let scope = WriteScope::under(&entry.write_roots).map_err(|why| {
            EngineError::Connections(format!("書き込み許可の指定が不正です: {why}"))
        })?;

        let target = Target {
            host: entry.host.clone(),
            port: entry.port,
            user: entry.user.clone(),
            id: Some(entry.id.clone()),
            pinned_fingerprint: entry.fingerprint.clone(),
            known_hosts: read_known_hosts(entry.known_hosts.as_deref()),
            write_scope: scope,
        };
        let auth = match self.auth_for(&entry, passphrase) {
            Ok(auth) => auth,
            // **出せない画面を案内しない**（Issue #13）。
            //
            // 実機の指摘: 「AI から `connect` を呼ぶと『画面で人が入れてください』と
            // 返るが、**アプリ側にプロンプトが一切出ない**。案内された側は詰みます」。
            //
            // パスフレーズの問いは人の経路にしか無かったので、**AI が頼めば
            // 人の画面に出る**ようにします（D42 と同じ形）。
            Err(EngineError::PassphraseNeeded { id }) => {
                // **もう繋がっているなら、立てません**（Issue #24 の 1 つ目）。
                //
                // 実機の報告は「**認証が通ったのに、待ちのまま**」でした。
                // 読むだけでは辻褄が合わず、**競合**だと分かりました ——
                //
                //   AI が connect を呼ぶ（パスフレーズが要る／まだ返っていない）
                //     → その間に人が画面から入れて、繋がる（**問いを畳む**）
                //       → AI 側の呼び出しがここへ来て、**畳まれた後に立て直す**
                //
                // 入口の `clear_questions_for` はこの順番を直せません
                // （AI の入口は人の成功より**前**に通っているため）。
                // **立てる直前に、いま繋がっているかを見ます。**
                let already = self.held.lock().await.live.contains_key(&id);
                if actor != Actor::Human && !already {
                    // **`send` は購読者が居ないと値を更新しません**（tokio の watch）。
                    // 画面がまだ購読していない瞬間に取りこぼすので、`send_replace` を使います。
                    self.passphrase_request.send_replace(Some(id.clone()));
                }
                return Err(EngineError::PassphraseNeeded { id });
            }
            Err(other) => return Err(other),
        };

        // **繋ぐ前に帯へ出し、画面が受け取るまで待つ**（D16）。
        // 誰がいつ開いたかが残らないなら、同じ 1 本を共有している意味がない。
        self.show(actor, &format!("connect {}", entry.id)).await?;

        let first = SshSession::connect(&target, &auth, self.band.clone(), &self.diag).await;
        // **使い捨ての機械の、初めてのホスト鍵**（2026-11-16・測定の席から）。
        //
        // VM は毎回新しく作るので、毎回「初めての相手」になり、そのたびに人が
        // 画面で鍵を確かめるまで、課金中の機械が止まっていました。
        // **人が先に「これから増える接続」の許可を出しているときだけ**、
        // 初めての鍵をそのまま登録して繋ぎます。食い違い（すり替えの疑い）は受けません。
        let first = match first {
            Err(sshboard_ssh::SshError::UntrustedHost {
                seen,
                trust: sshboard_ssh::Trust::Unknown,
            }) if self.first_key_is_vouched_for(&entry.id).await => {
                self.save_fingerprint(&entry.id, &seen.fingerprint)?;
                self.diag.info(
                    Stage::HostKey,
                    Some(&entry.id),
                    "「これから増える接続」の許可があるので、初めてのホスト鍵を登録しました",
                );
                let pinned = Target {
                    pinned_fingerprint: Some(seen.fingerprint.clone()),
                    ..target
                };
                SshSession::connect(&pinned, &auth, self.band.clone(), &self.diag).await
            }
            other => other,
        };
        let session = first
            // **ホスト鍵の不一致だけは、構造のまま上へ返す。**
            // 文字列に潰すと、画面が「この指紋で登録しますか」を出せず、
            // 人がそこで行き止まりになる（**実際になった**）。
            .map_err(|error| match error {
                sshboard_ssh::SshError::UntrustedHost { seen, trust } => {
                    let expected = match trust {
                        sshboard_ssh::Trust::Mismatch { expected } => Some(expected),
                        _ => None,
                    };
                    // **待っているものを言えるようにする**（Issue #24）。
                    // 畳むだけでは足りません —— 畳んだあと「では何を待っているのか」が
                    // 返らないと、AI は今度は「待ちは無い」と言って、やはり間違えます。
                    self.host_key_request.send_replace(Some(HostKeyAsk {
                        id: entry.id.clone(),
                        algorithm: seen.algorithm.clone(),
                        fingerprint: seen.fingerprint.clone(),
                        expected: expected.clone(),
                    }));
                    EngineError::UntrustedHost {
                        id: entry.id.clone(),
                        algorithm: seen.algorithm,
                        fingerprint: seen.fingerprint,
                        expected,
                    }
                }
                other => EngineError::Ssh(other),
            })?;
        let opened = Opened {
            id: entry.id.clone(),
            name: entry.name.clone(),
            tag: entry.tag.clone(),
            color: entry.color.clone(),
            fingerprint: session.host_key().fingerprint.clone(),
            host_key_algorithm: session.host_key().algorithm.clone(),
            write: WriteAccess {
                ai_roots: session.write_scope().roots().to_vec(),
                human_unrestricted: true,
            },
        };

        let mut held = self.held.lock().await;
        held.live.insert(
            entry.id.clone(),
            Live {
                session: Arc::new(session),
                opened: opened.clone(),
                // **繋いだ時点の値。**人が画面で見ている状態と食い違わせない。
                elevation: entry.elevation,
            },
        );
        // **開いたものを宛先にする。**開いたのに何も向いていない、を作らない。
        held.active = Some(entry.id.clone());
        // **開いた回数を数える**（Issue #8）。断ったときに「この起動で一度も
        // 繋いでいない」と言えるようにするためで、これ以外には使いません。
        held.opened_total += 1;
        let all = held.live.values().map(|l| l.opened.clone()).collect();
        drop(held);

        let _ = self.changed.send_replace(all);
        // **繋がったら問いを畳む**（Issue #13 / #24）。
        // 入口でも畳んでいますが、ここでも畳みます —— この間に AI が
        // 別の経路で立て直している見込みがあるためです。
        self.clear_questions_for(&entry.id);
        Ok(opened)
    }

    /// 切る。**繋がっていなくても失敗にしない**（同じ状態へ向かう操作なので）。
    ///
    /// `id` を省略すると、いまの宛先を切ります。
    pub async fn disconnect(&self, actor: Actor, id: Option<&str>) -> Option<Opened> {
        let target = {
            let held = self.held.lock().await;
            match id {
                Some(id) => id.to_owned(),
                None => held.active.clone()?,
            }
        };
        self.remove_live(&target, Some(actor)).await
    }

    /// **下の SSH が切れた接続を、表から外す**（2026-11-12・実機）。
    ///
    /// 切れているのに「開いている」と残すと、端末は `Channel send error`、繋ぎ直しは
    /// 「すでに繋がっています」で断られ、**画面から抜ける道がありませんでした。**
    /// 表を読む所・繋ぐ所・操作の前で呼びます。
    async fn drop_dead(&self) {
        let dead: Vec<String> = {
            let held = self.held.lock().await;
            held.live
                .iter()
                .filter(|(_, live)| live.session.is_closed())
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in dead {
            if self.remove_live(&id, None).await.is_some() {
                self.diag.error(
                    Stage::Reach,
                    Some(&id),
                    "SSH が切れていたので、開いている一覧から外しました",
                    "繋ぎ直してください（相手か網が切りました。sshboard は切っていません）",
                );
            }
        }
    }

    /// 表から 1 本外し、その出力と端末を片付けて画面へ知らせる。
    /// `by` が `None` なのは、**誰も切っていない**（SSH が勝手に切れた）とき。
    async fn remove_live(&self, target: &str, by: Option<Actor>) -> Option<Opened> {
        let target = target.to_owned();
        let mut held = self.held.lock().await;
        let closed = held.live.remove(&target).map(|l| l.opened);
        // **誰が切ったかを残す**（Issue #8）。
        // 切った直後は誰でも分かりますが、**踏まれるのは 30 分後**です。
        if let (true, Some(actor)) = (closed.is_some(), by) {
            held.last_closed = Some((target.clone(), actor));
        }
        if closed.is_some() {
            held.closed.insert(
                target.clone(),
                closed::closed_record(&target, by, closed::now_unix()),
            );
        }

        // **宛先が無いまま開いている、を作らない。**残っている 1 本へ移す。
        if held.active.as_deref() == Some(target.as_str()) {
            held.active = held.live.keys().next().cloned();
        }
        let all: Vec<Opened> = held.live.values().map(|l| l.opened.clone()).collect();
        drop(held);

        // **切ったら、その接続の出力も端末も片付けます**（D60）。
        //
        // 残すと、繋ぎ直したときに**前回の出力が混ざって出ます** ——
        // 人は「いま打ったもの」と「前に打ったもの」を見分けられません。
        // **端末を残すと、もっと悪い** —— 死んだ接続の端末が一覧に出続け、
        // AI は「開いている」と読んで打ちに行きます。
        if closed.is_some() {
            if let Some(stream) = self.streams.lock().await.remove(&target) {
                // 切ったら、伏せるために覚えた字も忘れます。
                stream.forget_masks();
            }
            let gone = self.console.lock().await.remove_on(&target);
            for open in gone {
                forget_typed(Some(&open));
                if let Some(console) = open.console {
                    console.close().await;
                }
            }
            self.publish_consoles().await;
        }

        if let (Some(open), Some(actor)) = (closed.as_ref(), by) {
            // 切断は取り消せないので、**受け取りが返らなくても切る**。
            // ここで失敗にすると「切れないまま繋がっている」という悪い方へ倒れる。
            let _ = self.show(actor, &format!("disconnect {}", open.id)).await;
            self.diag.info(Stage::Reach, Some(&open.id), "切りました");
        }
        let _ = self.changed.send_replace(all);
        closed
    }

    /// 帯へ 1 行載せ、**画面が受け取るまで待つ**（D16）。
    ///
    /// サーバーへ触らない操作（切断）でも通す。**片方だけ見えない、を作らない。**
    pub(crate) async fn show(&self, actor: Actor, text: &str) -> Result<(), EngineError> {
        let delivery = self.band.record(actor, text);
        match delivery.wait_acked(std::time::Duration::from_secs(2)).await {
            sshboard_band::DeliveryOutcome::Delivered => Ok(()),
            sshboard_band::DeliveryOutcome::TimedOut { acked, expected } => Err(EngineError::Ssh(
                sshboard_ssh::SshError::NotShown(format!("{acked}/{expected}")),
            )),
        }
    }

    /// 操作の宛先。**開いていなければ、そう言う。**
    ///
    /// **「開いていない」と「宛先が決まっていない」は別**です（Issue #8）。
    ///
    /// 実機の報告にあった文言 ——
    ///
    /// > **まだサーバーに繋がっていません。sshboard の画面で接続を開いてください**
    ///
    /// —— は、画面の旗ではなく**ここが返した `NotConnected` の表示文**でした
    /// （画面側の「繋がっていません」は別の文言です）。
    /// **画面が古い値を持っていたのではなく、実行体が本当に断っていた**わけです。
    ///
    /// 断る条件は 1 つ、**宛先が `live` の中に無い**こと。
    /// `disconnect` は「残っている 1 本へ移す」で塞いでいるはずなので、
    /// **開いているのに宛先が無いなら、塞ぎ切れていない道が在ります。**
    ///
    /// そのときは、
    ///
    /// - **記録に残す**（黙って断ると、原因が永久に分かりません）
    /// - **人へ効く手順を言う**（「接続を開いて」は、すでに開いている人に効きません）
    /// - **勝手に 1 本選ばない。**推測した相手へコマンドを流すのが一番危険です
    async fn session(&self) -> Result<Arc<SshSession>, EngineError> {
        self.drop_dead().await;
        // **名指しがあれば、画面の宛先は見ません**（AI の道具・`Engine::on`）。
        if let Some(id) = crate::named::current() {
            return self.session_on(&id).await;
        }
        let held = self.held.lock().await;
        if let Some(live) = held.active.as_ref().and_then(|id| held.live.get(id)) {
            return Ok(Arc::clone(&live.session));
        }

        // **1 本も開いていないなら、異常ではありません。**繋ぐ前なだけです。
        //
        // **それでも記録は残します**（Issue #8）。異常でないことと、
        // 黙ってよいことは別です —— 実機で「まだ繋がっていません」を踏んだとき、
        // **この起動で一度も繋いでいないのか、繋いだものが消えたのか**が
        // 分からず、**2 週間そこで止まりました。**
        if held.live.is_empty() {
            let total = held.opened_total;
            let closed = held.last_closed.clone();
            drop(held);

            let 経緯 = match closed {
                Some((id, who)) => format!(
                    "この起動で開いた回数 {total}、最後に切ったのは {id} を {}",
                    who.tag()
                ),
                None => format!("この起動で開いた回数 {total}"),
            };
            self.diag.error(
                Stage::Registry,
                None,
                format!("1 本も開いていません（{経緯}）"),
                "画面で接続を開いてください。\
                 **開いた回数が 0 なら、いま見えている画面は別の起動のものです** \
                 —— そのままこの行を貼って報告してください（Issue #8）",
            );
            return Err(EngineError::NotConnected);
        }

        // ここから先は**食い違い**です。開いているのに、宛先が指せていない。
        let open = held.live.len();
        let ids = held.live.keys().cloned().collect::<Vec<_>>().join(" , ");
        let pointing = held.active.clone();
        drop(held);

        self.diag.error(
            Stage::Registry,
            pointing.as_deref(),
            format!("宛先が決まっていないのに {open} 本開いています（開いているもの: {ids}）"),
            "画面でタブを押して宛先を選んでください。\
             この行が出たこと自体が不具合です（Issue #8）—— そのまま貼って報告してください",
        );
        Err(EngineError::NoTarget { open })
    }

    // --- 端末（D29 / D60） --------------------------------------------------

    /// **名前で指した接続の SSH**（D60）。
    ///
    /// 端末が接続ごとに持てるようになったので、**宛先でない接続の端末も
    /// 立てられなければなりません**（人は 3 台同時に作業します）。
    async fn session_on(&self, id: &str) -> Result<Arc<SshSession>, EngineError> {
        self.drop_dead().await;
        let held = self.held.lock().await;
        if let Some(live) = held.live.get(id) {
            return Ok(Arc::clone(&live.session));
        }
        drop(held);
        // **繋がっていない接続を指された。**宛先の話とは別なので、
        // `session()` の長い経緯の記録には寄せません（別の失敗です）。
        self.diag.error(
            Stage::Exec,
            Some(id),
            "その接続は開いていません",
            "先にその接続へ繋いでください（session_status で開いているものが分かります）",
        );
        Err(EngineError::NotConnected)
    }

    /// **どの接続の端末を指しているか。**名前で言われたらその接続、
    /// 言われなければ**いまの宛先**。どちらも無ければ `None`。
    pub async fn console_where(&self, given: Option<&str>) -> Option<String> {
        match given {
            Some(id) => Some(id.to_owned()),
            None => self.active().await.map(|open| open.id),
        }
    }

    /// 同じことを、**断るときに記録を残して**行う（Issue #10）。
    ///
    /// **追えない失敗は、直せない失敗**です。実機で端末が繋がらなかったとき、
    /// 記録に残っていたのは接続の 4 行だけで、端末の行は 1 本もありませんでした。
    async fn console_target(&self, given: Option<&str>) -> Result<String, EngineError> {
        if let Some(id) = self.console_where(given).await {
            return Ok(id);
        }
        self.diag.error(
            Stage::Exec,
            None,
            "端末を開けません（繋がっていません）",
            "先に接続を開いてください",
        );
        Err(EngineError::NotConnected)
    }

    /// **その接続のただ 1 本の番号。**2 本以上あるなら断ります。
    ///
    /// 接続の名前だけで指す口（画面がこれを使います）が、
    /// **本数が増えた日に黙って 1 本選ばない**ようにするための関所です。
    async fn only_console_on(&self, on: &str) -> Result<Option<u64>, EngineError> {
        match self.console.lock().await.the_one_on(on) {
            Ok(found) => Ok(found.map(|open| open.id)),
            Err(Ambiguous(many)) => {
                self.diag.error(
                    Stage::Exec,
                    Some(on),
                    format!("その接続には端末が {many} 本あります"),
                    "どの端末かを番号で指してください（list_consoles に出ています）",
                );
                Err(EngineError::ConsoleAmbiguous { open: many })
            }
        }
    }

    /// 誰がその接続の端末を握っているか。**画面はこれを見て入力を締めます。**
    ///
    /// **端末が立っていなくても、握りだけが先に在ることがあります** ——
    /// 人が許したが、まだ PTY を立てていない段（D42）。
    pub async fn console_holder(&self, on: &str) -> Option<Actor> {
        let slot = self.console.lock().await;
        slot.the_one_on(on).ok().flatten().map(|open| open.holder)
    }

    /// **いまの宛先の端末を誰が握っているか。**
    ///
    /// 画面は 1 枚のタブを見ているので、**宛先の話だけ**をします。
    /// 別の接続の握りを混ぜると、人は「誰が握っているのか」を読み違えます。
    pub async fn console_holder_active(&self) -> Option<Actor> {
        let target = self.active().await.map(|open| open.id)?;
        self.console_holder(&target).await
    }

    /// **その接続に端末（PTY）が立っているか。**
    pub async fn console_is_open(&self, on: &str) -> bool {
        self.console
            .lock()
            .await
            .on(on)
            .iter()
            .any(|open| open.is_up())
    }

    /// **いまの宛先に端末が立っているか。**立っていればその接続の識別子。
    pub async fn console_connection(&self) -> Option<String> {
        let target = self.active().await.map(|open| open.id)?;
        self.console_is_open(&target).await.then_some(target)
    }

    /// **許可は出ているが、まだ端末を立てていない接続**（Issue #29）。
    ///
    /// **なぜ要るか**: `console_holder` だけでは、AI は 2 つの状態を区別できません。
    ///
    /// ```text
    /// (a) 人がいま使っている（打鍵中。待つべき）
    /// (b) 許可は出たが、AI がまだ握っていない（呼べば取れる）
    /// ```
    ///
    /// どちらも「人が握っている」に見えたので、**人が何度許可を押しても
    /// AI は気づけませんでした。**
    pub async fn console_may_open(&self, actor: Actor) -> Option<String> {
        self.console
            .lock()
            .await
            .may_open(actor)
            .map(|open| open.connection.clone())
    }

    /// **いま人に尋ねている接続**（D42 / D60）。答えが出たら `None`。
    pub async fn console_asked_on(&self) -> Option<String> {
        self.console
            .lock()
            .await
            .request
            .as_ref()
            .map(|asked| asked.on.clone())
    }

    /// **その端末だけの出力**（D60 / Issue #21）。番号で指します。
    ///
    /// 立っていなければ `None`。**空文字と区別します** ——
    /// 空は「まだ何も出ていない」とも読めて、AI は打ち続けます。
    ///
    /// **接続ごとの出力（`stream_for`）とは別です。**同じ接続の中に、端末の出力と
    /// 用途別ツール（`run_readonly` / `read_log`）の出力が両方流れます。
    pub async fn console_tail_of(&self, id: u64) -> Option<String> {
        self.console
            .lock()
            .await
            .by_id(id)
            .and_then(|open| open.stream.as_ref())
            .map(|stream| stream.plain_tail())
    }

    /// 同じものを、接続の名前で。**2 本あるなら断ります。**
    pub async fn console_tail(&self, on: Option<&str>) -> Result<Option<String>, EngineError> {
        let Some(target) = self.console_where(on).await else {
            return Ok(None);
        };
        let Some(id) = self.only_console_on(&target).await? else {
            return Ok(None);
        };
        Ok(self.console_tail_of(id).await)
    }

    /// 立っている端末を全部並べる（D60）。**AI もここを読みます。**
    ///
    /// **人が開いた分も含めて全部**出します ——
    /// 「人が開いた端末を AI が読める」が、この製品の差です（PRD §4-0）。
    pub async fn console_list(&self) -> Vec<ConsoleFacts> {
        self.console.lock().await.facts()
    }

    /// 握っている側の変化を受け取る口。**画面が知らないまま AI が打っている、を作らない。**
    pub fn subscribe_console(&self) -> watch::Receiver<Option<Actor>> {
        self.console_changed.subscribe()
    }

    /// **画面が「いま何が見えているか」を言う**（PRD §4-0）。
    ///
    /// 言わないと、AI は**宛先の接続から推測するしかありません。**
    /// 推測は、同じサーバに 2 枚開いた日に必ず外れます。
    pub async fn report_on_screen(&self, shown: Vec<u64>, typing_into: Option<u64>) {
        *self.screen.lock().await = Some(OnScreen { shown, typing_into });
    }

    /// 画面が言ったこと。**まだ言っていなければ `None`。**
    pub async fn on_screen(&self) -> Option<OnScreen> {
        self.screen.lock().await.clone()
    }

    /// **開いている端末ぜんぶ**の変化を受け取る口（D60 の分割）。
    pub fn subscribe_consoles(&self) -> watch::Receiver<Vec<ConsoleFacts>> {
        self.consoles_changed.subscribe()
    }

    /// **その端末だけの出力の口**（D60）。画面は端末ごとにここを見ます。
    ///
    /// 接続ごとの出力を見せると、**同じサーバに 2 枚開いた日に
    /// 両方へ同じものが映ります。**
    pub async fn console_stream(&self, id: u64) -> Option<Arc<OutputStream>> {
        self.console
            .lock()
            .await
            .by_id(id)
            .and_then(|open| open.stream.clone())
    }

    /// 一覧が変わったことを押し出す。**変わったあとに必ず呼びます。**
    async fn publish_consoles(&self) {
        let all = self.console.lock().await.facts();
        let _ = self.consoles_changed.send_replace(all);
    }

    /// 端末を開いて握る（D29 / D60）。**その接続を既に誰かが握っていれば断ります。**
    pub async fn console_open(
        &self,
        actor: Actor,
        on: Option<&str>,
        cols: u32,
        rows: u32,
    ) -> Result<ConsoleOpened, EngineError> {
        let target = self.console_target(on).await?;

        // **AI が握れるのは、接続ごとに 1 本**（D60 を 2026-11-17 に改めた）。
        //
        // 以前は全体で 1 本でした。測定の席から、AWS と GCP を並べて測れないと
        // 報告があり、改めました。**どこで打っているかは接続で決まる**ので、
        // 接続ごとに 1 本なら人は読み違えません。同じ接続の 2 本目は下で断ります。
        // **AI が握るには、人の許可が要る**（D42）。**サーバーへ行く前に**尋ねます。
        self.ask_first(actor, &target).await?;

        // **自分が握っている端末があれば、それを使う**（2026-11-02・実機）。
        // 同じ接続に本物のシェルが 2 本あると、人の許可で 1 本が AI へ渡っていても
        // 「2 本あります。番号で指して」と断っていた（console_open に番号の引数は無い）。
        let mine = self.console.lock().await.held_by_on(&target, actor);
        let existing = match mine {
            Some(id) => Some(id),
            None => self.only_console_on(&target).await?,
        };
        {
            let slot = self.console.lock().await;
            // **この接続の端末を、別の側が握っているか。**
            //
            // ここは問うたあとで見ます。**人が握っているなら、人は問いを見たい** ——
            // 「AI が端末を使いたい」と出れば、渡すかどうかを人が決められます。
            if let Some(held) = existing.and_then(|id| slot.by_id(id)) {
                if held.holder != actor {
                    let holder = held.holder;
                    drop(slot);
                    self.diag.error(
                        Stage::Exec,
                        Some(&target),
                        format!("端末を開けません（{}が握っています）", who(holder)),
                        "人は画面の［取り返す］でいつでも取り返せます",
                    );
                    return Err(held_by(holder));
                }
            }
        }

        // **既に立っているなら、新しく立てません**（Issue #21）。
        //
        // それまでは握りを渡すたびに PTY を立て直しており、
        // **人と AI で別々のシェルが立っていました。**画面には
        // 「人と AI で共有します」と書いてあるのに、共有していませんでした。
        //
        // 実機ではこう出ました —— 人が `su -` して root になったあと AI へ渡すと、
        // **`Last login` が途中で出て、プロンプトが元の利用者に戻る。**
        // `su` も、カレントディレクトリも、環境変数も、実行中のジョブも消えます。
        if let Some(id) = existing {
            let mut slot = self.console.lock().await;
            if let Some(held) = slot.by_id_mut(id) {
                if held.is_up() {
                    held.holder = actor;
                    drop(slot);
                    self.diag.info(
                        Stage::Exec,
                        Some(&target),
                        format!("握りが{}へ移りました（同じシェルのまま）", who(actor)),
                    );
                    let _ = self.console_changed.send_replace(Some(actor));
                    self.publish_consoles().await;
                    return Ok(ConsoleOpened::TookOver);
                }
            }
        }

        // **方針の上限**（`PER_CONNECTION_LIMIT`）。構造ではありません。
        if !self.console.lock().await.room_on(&target) {
            self.diag.error(
                Stage::Exec,
                Some(&target),
                format!(
                    "この接続ではもう端末を開けません（上限 {} 本）",
                    crate::console::PER_CONNECTION_LIMIT
                ),
                "開いている端末を止めてから開き直してください",
            );
            return Err(EngineError::ConsoleLimitReached {
                limit: crate::console::PER_CONNECTION_LIMIT,
            });
        }

        let session = self.session_on(&target).await?;
        // **2 か所へ配ります**（D60 / Issue #21）——
        // この端末だけの出力と、画面が見ている接続ごとの出力。
        let only_this = Arc::new(OutputStream::new());
        let console = session
            .open_console(
                actor,
                cols,
                rows,
                vec![Arc::clone(&only_this), self.stream_for(&target).await],
                Some(self.tell_when_ended(&only_this)),
            )
            .await?;

        let mut slot = self.console.lock().await;
        // 立てている間に別の側が入っていたら、立てたものは捨てて断る。
        if let Some(held) = existing.and_then(|id| slot.by_id(id)) {
            if held.holder != actor {
                let holder = held.holder;
                drop(slot);
                console.close().await;
                return Err(held_by(holder));
            }
        }
        let id = match existing {
            Some(id) => id,
            None => slot.add(&target, actor),
        };
        let previous = slot.attach(id, console, only_this);
        drop(slot);
        if let Some(previous) = previous {
            previous.close().await;
        }

        // **開けたことも残す。**失敗だけ残すと、「開いたのに映らない」を追えません
        // （実機がまさにその形でした・Issue #10）。
        self.diag.info(
            Stage::Exec,
            Some(&target),
            format!("端末を開きました（#{id}・{}・{cols}×{rows}）", who(actor)),
        );
        let _ = self.console_changed.send_replace(Some(actor));
        self.publish_consoles().await;
        Ok(ConsoleOpened::Fresh)
    }

    /// **もう 1 枚、新しく立てる**（D60 の分割・2026-10-06）。
    ///
    /// `console_open` は「既に在るなら握り直す」です（Issue #21 ——
    /// 握りを渡すたびに PTY を立て直すと、人の `su -` が消えます）。
    /// **同じサーバに 2 画面**はその逆で、**毎回新しいシェル**が要ります ——
    ///
    /// > 同じサーバに２画面入る場合もある
    ///
    /// **別の口にしてあります。**同じ口に旗を立てると、
    /// 握り直したいときに新しく立ててしまう事故が起きます（それが #21 でした）。
    ///
    /// 返るのは**新しい端末の番号**。
    pub async fn console_open_new(
        &self,
        actor: Actor,
        on: &str,
        cols: u32,
        rows: u32,
    ) -> Result<u64, EngineError> {
        // **AI が握れるのは、接続ごとに 1 本**（D60 改）。問う前に見ます。
        if actor != Actor::Human {
            let already = self.console.lock().await.held_by_on(on, actor);
            if already.is_some() {
                self.diag.error(
                    Stage::Exec,
                    Some(on),
                    format!("端末を開けません（{on} では既に握っています）"),
                    "AI が握れるのは接続ごとに 1 本です。いま握っている端末を使ってください",
                );
                return Err(EngineError::ConsoleOnOtherConnection { id: on.to_owned() });
            }
        }
        self.ask_first(actor, on).await?;

        // **方針の上限**（`PER_CONNECTION_LIMIT`）。構造ではありません。
        if !self.console.lock().await.room_on(on) {
            self.diag.error(
                Stage::Exec,
                Some(on),
                format!(
                    "この接続ではもう端末を開けません（上限 {} 枚）",
                    crate::console::PER_CONNECTION_LIMIT
                ),
                "開いている端末を止めてから開き直してください",
            );
            return Err(EngineError::ConsoleLimitReached {
                limit: crate::console::PER_CONNECTION_LIMIT,
            });
        }

        let session = self.session_on(on).await?;
        // **2 か所へ配ります**（Issue #21）——
        // この端末だけの出力と、画面が見ている接続ごとの出力。
        let only_this = Arc::new(OutputStream::new());
        let console = session
            .open_console(
                actor,
                cols,
                rows,
                vec![Arc::clone(&only_this), self.stream_for(on).await],
                Some(self.tell_when_ended(&only_this)),
            )
            .await?;

        let mut slot = self.console.lock().await;
        // **人が新しく開いたら、それより前の許可の控えは外す**（2026-10-26・実機）。
        // 残すと、接続の名前で指す口が「2 本あります」で詰まりました。
        let dropped = if actor == Actor::Human {
            slot.drop_unopened_on(on)
        } else {
            0
        };
        let id = slot.add(on, actor);
        let previous = slot.attach(id, console, only_this);
        drop(slot);
        if let Some(previous) = previous {
            previous.close().await;
        }

        self.diag.info(
            Stage::Exec,
            Some(on),
            format!("端末を開きました（#{id}・{}・{cols}×{rows}）", who(actor)),
        );
        if dropped > 0 {
            self.diag.info(
                Stage::Exec,
                Some(on),
                "人が新しく開いたので、それより前の AI への許可を外しました（使うなら、もう一度渡すか頼んでください）"
                    .to_string(),
            );
        }
        let _ = self.console_changed.send_replace(Some(actor));
        self.publish_consoles().await;
        Ok(id)
    }

    /// 打ち込む。**握っている側だけ**（D29）。番号で指します。
    ///
    /// **通った打鍵は記録しません。**1 キーずつ残すと記録が溢れ、
    /// **打った中身がそのまま残る**ことにもなります（パスワードを打つ人が居ます）。
    /// 残すのは**断った事実だけ**です — Issue #10 の「入力が届かない」を追う材料。
    pub async fn console_type_into(
        &self,
        actor: Actor,
        id: u64,
        bytes: &[u8],
    ) -> Result<(), EngineError> {
        if actor == Actor::Human {
            // **人が端末に打った。**続けて断られて止めていた「保存したパスワードを使う口」を解きます。
            self.login_person_acted().await;
        }
        let slot = self.console.lock().await;
        let Some(here) = slot.by_id(id) else {
            drop(slot);
            self.refuse_typing_because_nothing_is_open("");
            return Err(EngineError::ConsoleNotOpen);
        };
        if here.holder != actor {
            let holder = here.holder;
            let on = here.connection.clone();
            drop(slot);
            self.diag.error(
                Stage::Exec,
                Some(&on),
                format!(
                    "打鍵を断りました（{}が打ち、{}が握っています）",
                    who(actor),
                    who(holder)
                ),
                "同時に触れるのは 1 人です。人は［取り返す］で取り返せます",
            );
            return Err(held_by(holder));
        }
        match here.console.clone() {
            Some(console) => {
                // **錠を離してから送ります。**送りが詰まっても、他の呼び出しは止めません。
                drop(slot);
                Ok(console.type_in(bytes).await?)
            }
            None => {
                let on = here.connection.clone();
                drop(slot);
                self.refuse_typing_because_nothing_is_open(&on);
                Err(EngineError::ConsoleNotOpen)
            }
        }
    }

    /// 同じものを、接続の名前で。**2 本あるなら断ります。**
    pub async fn console_type(
        &self,
        actor: Actor,
        on: Option<&str>,
        bytes: &[u8],
    ) -> Result<(), EngineError> {
        // **繋がっていないときも「端末が開いていません」**で断ります。
        // 断り方を変えると、画面と MCP の扱いが変わります（Issue #10 の契約）。
        let Some(target) = self.console_where(on).await else {
            self.refuse_typing_because_nothing_is_open("");
            return Err(EngineError::ConsoleNotOpen);
        };
        let Some(id) = self.only_console_on(&target).await? else {
            self.refuse_typing_because_nothing_is_open(&target);
            return Err(EngineError::ConsoleNotOpen);
        };
        self.console_type_into(actor, id, bytes).await
    }

    fn refuse_typing_because_nothing_is_open(&self, on: &str) {
        self.diag.error(
            Stage::Exec,
            // **空の識別子を添えません。**空の札が付いた行は、
            // 「どこの話か分からない行」として読む人を迷わせます。
            (!on.is_empty()).then_some(on),
            "打鍵を断りました（端末が開いていません）",
            "先に端末を開いてください",
        );
    }

    /// 窓の大きさを伝える。**握りに関係なく通します** ——
    /// 画面の大きさは、誰が握っているかとは別の話です。
    pub async fn console_resize(
        &self,
        on: Option<&str>,
        cols: u32,
        rows: u32,
    ) -> Result<(), EngineError> {
        let target = self
            .console_where(on)
            .await
            .ok_or(EngineError::ConsoleNotOpen)?;
        let id = self
            .only_console_on(&target)
            .await?
            .ok_or(EngineError::ConsoleNotOpen)?;
        self.console_resize_of(id, cols, rows).await
    }

    /// 握りを取り返す。**人は常に勝ちます**（D29）。
    ///
    /// AI は、誰も握っていないか自分が握っているときだけ取れます。
    /// **AI が人から奪える形にしない。**
    pub async fn console_take(&self, actor: Actor, on: Option<&str>) -> Result<(), EngineError> {
        let target = self
            .console_where(on)
            .await
            .ok_or(EngineError::ConsoleNotOpen)?;
        // **AI が握るには、人の許可が要る**（D42）。
        self.ask_first(actor, &target).await?;
        let existing = self.only_console_on(&target).await?;
        let mut slot = self.console.lock().await;
        let previous = existing
            .and_then(|id| slot.by_id(id))
            .map(|open| open.holder);
        match previous {
            Some(holder) if holder != actor && actor != Actor::Human => {
                drop(slot);
                self.diag.error(
                    Stage::Exec,
                    Some(&target),
                    format!("握りを渡しませんでした（{}が握っています）", who(holder)),
                    "AI は人から奪えません（D29）",
                );
                Err(held_by(holder))
            }
            previous => {
                slot.hold(&target, actor);
                drop(slot);
                // **握りが移ったことを残す。**誰が打っていたのかが後から読めないと、
                // 「打てなくなった」の切り分けができません（Issue #10）。
                self.diag.info(
                    Stage::Exec,
                    Some(&target),
                    match previous {
                        Some(holder) => {
                            format!("握りが{}から{}へ移りました", who(holder), who(actor))
                        }
                        None => format!("{}が握りました", who(actor)),
                    },
                );
                let _ = self.console_changed.send_replace(Some(actor));
                self.publish_consoles().await;
                Ok(())
            }
        }
    }

    /// **人の側から AI へ渡す**（案・1 枚目「AI に渡す」・2026-10-23）。
    ///
    /// それまで、握りが AI へ移る道は **1 本だけ**でした ——
    /// **AI が頼み、人が許す。**案は逆向きも描いています（人が先に渡す）。
    /// 実機の指摘（2026-09-06）——「AI に渡すときに［止める］を押さないといけません」。
    ///
    /// ## 人へ問い直しません
    ///
    /// `console_take(Actor::Ai, ..)` を通すと D42 の問いが出ます。
    /// **人が渡しているのに人へ問うのは、押したのに何も起きないのと同じ**です。
    /// ここでは `ask_first` を通しません。**人の操作そのものが許可**です。
    ///
    /// ## 画面にしか置きません
    ///
    /// **MCP には出しません。**出すと AI が自分へ渡せます ——
    /// D42（AI が握るには人の許可が要る）が無くなるのと同じです。
    ///
    /// ## 取り返しは勝ちます
    ///
    /// 渡したあとも `console_take(Actor::Human, ..)` が通ります（D29）。
    pub async fn console_give(&self, on: Option<&str>) -> Result<(), EngineError> {
        let target = self
            .console_where(on)
            .await
            .ok_or(EngineError::ConsoleNotOpen)?;
        let existing = self.only_console_on(&target).await?;
        let mut slot = self.console.lock().await;
        let previous = existing
            .and_then(|id| slot.by_id(id))
            .map(|open| open.holder);
        slot.hold(&target, Actor::Ai);
        // **出ている問いを消します。**残すと、人は答え終わった問いを
        // もう一度押すことになります（渡したのだから、頼みはもう済んでいます）。
        if slot
            .request
            .as_ref()
            .is_some_and(|asking| asking.on == target)
        {
            slot.request = None;
        }
        drop(slot);

        // **誰が渡したのかを残す。**「AI がいつ握ったのか」を後から読める形に
        // しておかないと、打てなくなった側の切り分けができません（Issue #10）。
        self.diag.info(
            Stage::Exec,
            Some(&target),
            match previous {
                Some(Actor::Ai) => "人が渡しましたが、AI が既に握っていました".to_owned(),
                Some(holder) => format!("人が握りを{}から AI へ渡しました", who(holder)),
                None => "人が握りを AI へ渡しました".to_owned(),
            },
        );
        let _ = self.console_changed.send_replace(Some(Actor::Ai));
        self.publish_consoles().await;
        Ok(())
    }

    /// **AI の側から人へ返す**（Windows 実機・2026-10-26）。**シェルは閉じません。**
    ///
    /// それまで AI の口は `console_stop` だけで、シェルごと閉じました。
    /// 人が `su -` した状態を保ったまま、人と AI が交互に打つ段取りが成り立たず、
    /// **人は毎回画面で取り返していました。**
    ///
    /// **AI の力を狭める向き**なので、MCP に置きます。握り直すには、
    /// 人の［AI に渡す］か、頼んで人が許すか（D42）のどちらかのまま。
    ///
    /// **握っていないものは動かしません**（人の握りを AI が触らない）。赤くもしません。
    pub async fn console_release(&self, actor: Actor, on: Option<&str>) -> Result<(), EngineError> {
        let target = self
            .console_where(on)
            .await
            .ok_or(EngineError::ConsoleNotOpen)?;
        let mut slot = self.console.lock().await;
        let holds = slot
            .the_one_on(&target)
            .ok()
            .flatten()
            .is_some_and(|open| open.holder == actor);
        if !holds || actor == Actor::Human {
            return Ok(());
        }
        slot.hold(&target, Actor::Human);
        drop(slot);
        self.diag.info(
            Stage::Exec,
            Some(&target),
            format!("{}が握りを人へ返しました（シェルはそのまま）", who(actor)),
        );
        let _ = self.console_changed.send_replace(Some(Actor::Human));
        self.publish_consoles().await;
        Ok(())
    }

    /// **AI が端末を使いたいと言っているか**（D42）。画面はこれを見て問いを出します。
    pub async fn console_request(&self) -> Option<Actor> {
        self.console
            .lock()
            .await
            .request
            .as_ref()
            .map(|asked| asked.by)
    }

    /// **どの接続について頼まれているか**（D60）。
    pub async fn console_request_on(&self) -> Option<String> {
        self.console_asked_on().await
    }

    /// 頼みの変化を受け取る口。**押し出さないと、人は気づけません。**
    pub fn subscribe_console_request(&self) -> watch::Receiver<Option<Actor>> {
        self.console_request_changed.subscribe()
    }

    /// 人が答える（D42）。**答えられるのは人だけ。**
    ///
    /// 自分で自分を許可できたら、許可の意味がありません。
    /// 許したら、その場で握りが移ります。**もう［止める］を押させません。**
    pub async fn console_answer(&self, actor: Actor, allow: bool) -> Result<(), EngineError> {
        if actor != Actor::Human {
            return Err(EngineError::ConsoleApprovalNeeded);
        }
        let mut slot = self.console.lock().await;
        let Some(asked) = slot.request.take() else {
            // 問いが無いのに答えた。**同じ状態へ向かうので失敗にしません。**
            drop(slot);
            let _ = self.console_request_changed.send_replace(None);
            return Ok(());
        };
        // **渡すのは、頼まれた接続だけ**（D60）。
        // 答えるまでに宛先が動いていても、**頼んでいない接続へ握りは渡りません。**
        if allow {
            slot.hold(&asked.on, asked.by);
        }
        drop(slot);

        self.diag.info(
            Stage::Exec,
            Some(&asked.on),
            if allow {
                format!("人が許可しました。握りが{}へ移りました", who(asked.by))
            } else {
                format!("人が断りました。{}は握れません", who(asked.by))
            },
        );
        let _ = self.console_request_changed.send_replace(None);
        if allow {
            let _ = self.console_changed.send_replace(Some(asked.by));
            self.publish_consoles().await;
        }
        Ok(())
    }

    /// **AI は、握る前に人へ頼む**（D42）。人はそのまま通ります。
    ///
    /// 実機の指摘（2026-09-06）から入れました。
    ///
    /// > AI に端末を渡すときに「止める」を押さないといけません。
    /// > これだと **AI からのアクションが分からない**ので、
    /// > 「AI が操作をするために許可しますか」みたいなアラートで人に気づかせないと。
    ///
    /// **握り手が居なくても頼ませます。**「居ないなら黙って取れる」だと、
    /// **人は AI が触ったことに気づけません。**
    async fn ask_first(&self, actor: Actor, on: &str) -> Result<(), EngineError> {
        if actor == Actor::Human {
            return Ok(());
        }
        let mut slot = self.console.lock().await;
        // すでに握っているなら、頼み直させません（打鍵のたびに問いが出ます）。
        let mine = slot.on(on).iter().any(|open| open.holder == actor);
        if mine {
            return Ok(());
        }
        // **人が先に出した期限付きの許可**（2026-11-16）。
        // ただし**人が握っている端末へは効かせません** —— 許可は「尋ねない」で、
        // 「人が打っている所へ割り込む」ではありません。そのときは元どおり尋ねます。
        let human_is_holding = slot.on(on).iter().any(|open| open.holder == Actor::Human);
        if !human_is_holding && self.console_granted_on(on).await {
            drop(slot);
            self.diag.info(
                Stage::Exec,
                Some(on),
                format!("人が先に出した期限付きの許可で、{}へ通しました", who(actor)),
            );
            return Ok(());
        }
        // **催促を積み上げない。**何度呼ばれても、人に出る問いは 1 つ。
        // ただし**宛先が変わったら別の頼み**です（同じ問いにすると、人は
        // どの接続を許したのか分からないまま押します）。
        let asking = ConsoleRequest {
            on: on.to_owned(),
            by: actor,
        };
        let is_new = slot.request.as_ref() != Some(&asking);
        slot.request = Some(asking);
        drop(slot);

        if is_new {
            self.diag.info(
                Stage::Exec,
                Some(on),
                format!(
                    "{}が端末を使いたいと言っています。人の答え待ちです",
                    who(actor)
                ),
            );
            let _ = self.console_request_changed.send_replace(Some(actor));
        }
        Err(EngineError::ConsoleApprovalNeeded)
    }

    /// 止める（D29 の停止ボタン）。**握っている側と、人だけ。**番号で指します。
    ///
    /// 帯の受け取りを待ちません。切断と同じ扱いです — **止まらない停止は、
    /// 無い方がまし。**握りも外すので、次の側が開き直せます。
    /// シェルが自分で終わったときに呼ぶ手を作る。**印はその端末だけの出力**（番号はまだ無いので）。
    fn tell_when_ended(&self, only_this: &Arc<OutputStream>) -> Box<dyn FnOnce() + Send + 'static> {
        let tell = self.console_ended.clone();
        let mark = Arc::clone(only_this);
        Box::new(move || {
            // 受け手が居なければ（片付けが回っていない）、閉じられないだけ。止めない。
            let _ = tell.send(mark);
        })
    }

    /// **シェルが終わった端末を閉じ続ける**（2026-10-26）。アプリが起動時に 1 本だけ回します。
    ///
    /// > こうなったとき、ターミナル表示をもどしてほしいですね。初期？のときとか。
    ///
    /// `exit` でログインシェルを抜けると、「ログアウト」の字が出たまま、終わった端末が
    /// 一覧にも画面にも残っていました。**［止める］と同じ片付け**をして、画面を
    /// 端末を開く前の形へ戻します。2 回目以降の呼び出しは何もしません。
    pub async fn run_console_reaper(&self) {
        let Some(mut ended) = self.console_ended_rx.lock().await.take() else {
            return;
        };
        while let Some(mark) = ended.recv().await {
            self.close_ended_console(&mark).await;
        }
    }

    async fn close_ended_console(&self, mark: &Arc<OutputStream>) {
        let mut slot = self.console.lock().await;
        let Some(id) = slot.id_of_stream(mark) else {
            // もう止めてある（［止める］で閉じたあとに、遅れて知らせが来た）。
            return;
        };
        let on = slot
            .by_id(id)
            .map(|open| open.connection.clone())
            .unwrap_or_default();
        let gone = slot.remove(id);
        drop(slot);
        forget_typed(gone.as_ref());
        if let Some(console) = gone.and_then(|open| open.console) {
            console.close().await;
        }
        self.diag.info(
            Stage::Exec,
            (!on.is_empty()).then_some(on.as_str()),
            format!("シェルが終わったので、端末を閉じました（#{id}）"),
        );
        let _ = self.console_changed.send_replace(None);
        self.publish_consoles().await;
    }

    pub async fn console_stop_of(&self, actor: Actor, id: u64) -> Result<(), EngineError> {
        let mut slot = self.console.lock().await;
        let Some(here) = slot.by_id(id) else {
            // 無いものを止めた。**同じ状態へ向かうので失敗にしません。**
            return Ok(());
        };
        let on = here.connection.clone();
        // **人は常に勝つ**（D29）。ここは 1 ミリも緩めない。
        if actor != Actor::Human && here.holder != actor {
            let holder = here.holder;
            drop(slot);
            self.diag.error(
                Stage::Exec,
                Some(&on),
                format!(
                    "端末を止めさせませんでした（{}が止めようとし、{}が握っています）",
                    who(actor),
                    who(holder)
                ),
                "止められるのは、握っている側と人だけです（D29）",
            );
            return Err(held_by(holder));
        }
        // **握りも一緒に外します。**外さないと、人が止めた直後に
        // AI が頼まず開き直せます（D29・人は常に勝つ）。
        let gone = slot.remove(id);
        drop(slot);
        forget_typed(gone.as_ref());

        if let Some(console) = gone.and_then(|open| open.console) {
            console.close().await;
            // **段階は `Exec`。**端末は「繋がったあとのコマンド」で、到達ではありません
            // （他の端末の記録と並べて読めるように揃えました・Issue #10）。
            self.diag.info(
                Stage::Exec,
                Some(&on),
                format!("端末を止めました（#{id}・{}）", who(actor)),
            );
        }
        let _ = self.console_changed.send_replace(None);
        self.publish_consoles().await;
        Ok(())
    }

    /// 同じものを、接続の名前で。**2 本あるなら断ります。**
    pub async fn console_stop(&self, actor: Actor, on: Option<&str>) -> Result<(), EngineError> {
        let target = self
            .console_where(on)
            .await
            .ok_or(EngineError::ConsoleNotOpen)?;
        let Some(id) = self.only_console_on(&target).await? else {
            // 開いていないものを止めた。**失敗にしません**（同じ状態へ向かいます）。
            let _ = self.console_changed.send_replace(None);
            return Ok(());
        };
        self.console_stop_of(actor, id).await
    }

    // --- 読み取り -----------------------------------------------------------

    pub async fn list_dir(&self, actor: Actor, path: &str) -> Result<Vec<DirEntry>, EngineError> {
        Ok(self.session().await?.list_dir(actor, path).await?)
    }

    /// **AI がこの宛先へ書けるか**（UI 案・2026-10-21）。
    ///
    /// ファイルの一覧に「書ける / 読むだけ」を行ごとに出すために使います。
    /// D22 の囲いは**既定が空**なので、**何も印が付かないのが普通の状態**です。
    ///
    /// **判定は `WriteScope` が唯一の出どころ。**画面側で同じ規則を書き直すと、
    /// **片方だけ直る日**が来ます（D39）—— しかもここは
    /// 「AI が書ける所」を示す印なので、ずれると**嘘の安心**になります。
    ///
    /// 繋がっていなければ `false`（**書けない側に倒す**）。
    pub async fn ai_may_write(&self, path: &str, as_dir: bool) -> bool {
        self.sync_write_scopes().await;
        let Ok(session) = self.session().await else {
            return false;
        };
        let scope = session.write_scope();
        if as_dir {
            scope.permits_dir(path).is_ok()
        } else {
            scope.permits(path).is_ok()
        }
    }

    /// 1 件の属性。**権限と更新日時は「なぜ読めないのか」を説明する材料。**
    pub async fn stat(&self, actor: Actor, path: &str) -> Result<FileFacts, EngineError> {
        Ok(self.session().await?.stat(actor, path).await?)
    }

    pub async fn read_file(&self, actor: Actor, path: &str) -> Result<Vec<u8>, EngineError> {
        Ok(self.session().await?.read_file(actor, path).await?)
    }

    /// 上限つきで読む。**`limit` より 1 バイトだけ多く読んだ所でやめます**
    /// （返りが `limit` より長ければ、上限を超えています）。
    ///
    /// 画面や AI へ中身を返す所はこちらを使います。丸ごと読んでから大きさを見ると、
    /// 終わらないファイル（`/dev/zero`）や巨大なログでメモリを使い切ります。
    pub async fn read_file_capped(
        &self,
        actor: Actor,
        path: &str,
        limit: u64,
    ) -> Result<Vec<u8>, EngineError> {
        Ok(self
            .session()
            .await?
            .read_file_capped(actor, path, limit)
            .await?)
    }

    /// コマンドを 1 回打つ。**stderr も終了コードも返します**（握り潰さない）。
    pub async fn exec(&self, actor: Actor, command: &str) -> Result<Ran, EngineError> {
        self.exec_with_stdin(actor, command, None).await
    }

    /// 同じものを、**標準入力を渡して**打つ（D48 / Issue #19）。
    ///
    /// **渡したものは画面にも記録にも出ません。**出るのは `$ {command}` と、
    /// サーバーが返したものだけ —— 今までと同じです。
    async fn exec_with_stdin(
        &self,
        actor: Actor,
        command: &str,
        stdin: Option<&str>,
    ) -> Result<Ran, EngineError> {
        let ran = self
            .session()
            .await?
            .exec_with_stdin(actor, command, stdin)
            .await?;

        // **打ったものと、返ってきたものを画面へ出す**（Issue #14 の 2 つ目）。
        //
        // 実機の指摘:
        //
        // > 用途別ツールは実際にサーバーでコマンドを走らせているので、
        // > **端末に出ないほうが不自然**です
        //
        // **そのとおりでした。**`exec` は共有している出力へ 1 バイトも流しておらず、
        // **AI がサーバーで何を見たのかを、人は追えません**でした。
        // 端末（D29）と `tail -f` は流しているのに、ここだけ抜けていました。
        //
        // 別のタブ（履歴）へ寄せる案は採りません ——
        // **見る場所が 1 つで済み、人が打った分と AI が打った分が同じ時系列に並ぶ**
        // 方が、「1 つのシェルを共有する」という説明と見え方が一致します。
        //
        // **`tail -f` と混ざります。**出どころの札（D41）は付けていません ——
        // 混ざって困ると分かってから足します（YAGNI）。
        // **いまは「出ない」方が困っている**ので、まず出します。
        self.echo_to_screen(command, &ran).await;
        Ok(ran)
    }

    /// 打ったものと返ってきたものを、端末の面へ流す。
    ///
    /// **失敗しても握り潰しません**が、**ここで操作を失敗にもしません** ——
    /// 画面へ出せなかったことを理由に、成功したコマンドを失敗扱いにすると、
    /// **AI は同じものを打ち直します**（サーバーで 2 回走ります）。
    async fn echo_to_screen(&self, command: &str, ran: &Ran) {
        let mut shown = format!("$ {command}\r\n");
        if !ran.out.is_empty() {
            shown.push_str(&ran.out.replace('\n', "\r\n"));
        }
        if !ran.err.is_empty() {
            shown.push_str(&ran.err.replace('\n', "\r\n"));
        }
        // **終了コードは、0 でないときだけ。**0 を毎回出すと画面が埋まります。
        // **返してこないサーバーもある**ので、そのときは黙ります。
        if let Some(status) = ran.status {
            if status != 0 {
                shown.push_str(&format!("[終了コード {status}]\r\n"));
            }
        }
        // **走ったのはいまの宛先**なので、その接続の面へ出します（D60）。
        if self.stream().await.push(shown.as_bytes()).is_err() {
            // 人が［止める］を押している。**そういう状態なので、記録もしません。**
            self.diag.info(
                Stage::Exec,
                None,
                "出力が止められているので画面へ出しません",
            );
        }
    }

    // --- 許可リストのコマンド（D3） -----------------------------------------

    /// 許可リストの置き場所。**接続一覧と同じディレクトリ。**
    ///
    /// 2 か所に置くと、人は「どちらを編集したのか」を追えなくなります。
    pub fn readonly_path(&self) -> PathBuf {
        self.beside_connections("readonly.toml")
    }

    /// 断った事実の置き場所（D3 追記）。
    pub fn readonly_refusals_path(&self) -> PathBuf {
        self.beside_connections("readonly-refused.log")
    }

    /// 操作の側の、断った記録。**読み取りのものと混ぜません**（2026-09-27）。
    /// 混ぜると、**人はどちらのファイルへ足せばよいか分かりません。**
    pub fn operations_refusals_path(&self) -> PathBuf {
        self.beside_connections("operations-refused.log")
    }

    fn beside_connections(&self, name: &str) -> PathBuf {
        self.connections_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(name)
    }

    /// 人が許したコマンド全部。**製品は既定を 1 本も持ちません**（D3 追記）。
    pub fn readonly_commands(&self) -> Result<Vec<ReadonlyCommand>, EngineError> {
        Ok(self.allowlist()?.commands().to_vec())
    }

    /// 許可された 1 本を走らせる（D3）。
    ///
    /// **AI が渡せるのは識別子だけです。**引数で文字列がシェルへ渡る口はありません。
    /// 走るのは、人が `readonly.toml` に書いた文字列そのものです。
    ///
    /// **許可の判定はサーバーへ触る前に済ませます。**繋がっていないことより先に
    /// 「許可されていない」を返すのは、繋がった瞬間だけ何でも通る作りを
    /// テストで捕まえられるようにするためです。
    /// 状態を変える操作の置き場所（D45）。**`readonly.toml` とは別のファイル。**
    pub fn operations_path(&self) -> PathBuf {
        self.beside_connections("operations.toml")
    }

    /// 人が書いた一覧。**既定は空 ＝ 1 本も走りません。**
    pub fn operations(&self) -> Result<Operations, EngineError> {
        Operations::load_or_empty(&self.operations_path())
            .map_err(|error| EngineError::Allowlist(error.to_string()))
    }

    /// いま人に問うている操作。**秘密は載りません。**
    /// **AI が出した提案**（まだ登録されていません）。
    pub fn operation_proposal(&self) -> Option<OperationProposal> {
        let waiting = self.operation_proposal.borrow().clone()?;
        // **登録済みになった id は、もう待っていない**（実機・2026-12-09）。
        // 人が手で operations.toml に足した場合も含めて、居残らせない。
        if self.is_registered(&waiting.id) {
            self.operation_proposal.send_replace(None);
            return None;
        }
        Some(waiting)
    }

    /// `operations.toml` にその id が在るか。読めなければ「無い」と見る
    /// （読めない一覧は走らせる側で断るので、ここで提案まで消さない）。
    fn is_registered(&self, id: &str) -> bool {
        Operations::load_or_empty(&self.operations_path())
            .map(|listed| listed.get(id).is_some())
            .unwrap_or(false)
    }

    pub fn subscribe_operation_proposal(&self) -> watch::Receiver<Option<OperationProposal>> {
        self.operation_proposal.subscribe()
    }

    /// **AI が提案を置く。**書き込みはしません。
    ///
    /// **組み立てた文字列は、そのまま人へ出ます。**だから
    /// ここで検品します —— 踏ませない語（D47）と、上限の無い指定は
    /// **人に見せる前に**断ります。見せてから断ると、
    /// 人は「押したのに入らない」に当たります。
    pub async fn propose_operation(
        &self,
        actor: Actor,
        proposal: OperationProposal,
    ) -> Result<(), EngineError> {
        // **`Operations::parse` に通して検品する。**規則の出どころを 2 つにしない。
        let as_toml = format!(
            "version = 1\n\n[[operation]]\nid = {:?}\nrun = {:?}\ndescription = {:?}\nmax_per_hour = {}\n",
            proposal.id, proposal.run, proposal.description, proposal.max_per_hour
        );
        Operations::parse(&as_toml).map_err(|error| EngineError::BadArgument(error.to_string()))?;

        // **登録済みの id は受けない**（実機・2026-12-09）。受けると提案が居残り、
        // 画面で押しても「既に在ります」で登録できない。
        if self.is_registered(&proposal.id) {
            return Err(EngineError::BadArgument(format!(
                "{} はもう登録されています。run_operation で走らせてください\
                 （中身を変えたいなら、人に operations.toml を直してもらってください）",
                proposal.id
            )));
        }

        // **黙って上書きしない**（2026-10-26）。**帯へ出す前に**見ます ——
        // 断ったものを「聞いています」と帯に出すと、人は聞かれたと読みます。
        // 別の提案が答えを待っていたら断る。
        // 同じ id の出し直し（直した版を見せる）は通す。
        let waiting = self
            .operation_proposal
            .borrow()
            .as_ref()
            .map(|held| held.id.clone());
        if let Some(waiting) = waiting.filter(|held| *held != proposal.id) {
            self.diag.warn(
                Stage::Exec,
                None,
                format!(
                    "提案 {} を断りました（{waiting} がまだ人の答えを待っています）",
                    proposal.id
                ),
            );
            return Err(EngineError::ProposalPending { id: waiting });
        }

        // **帯に出す。**提案そのものが人の目に触れないと、
        // 画面の外へ出るのを止められません。
        let told = self
            .show(
                actor,
                &format!(
                    "propose_operation `{}` — **登録してよいか聞いています**: {}",
                    proposal.id, proposal.run
                ),
            )
            .await;
        if let Err(error) = told {
            self.diag
                .warn(Stage::Exec, None, format!("帯へ出せませんでした: {error}"));
        }

        // **`send` ではなく `send_replace`。**
        //
        // `watch::Sender::send` は**受け手が 0 本だと失敗し、値も入りません。**
        // それを `let _ =` で捨てていたので、**提案が消えていました** ——
        // 実機（2026-10-23）で「5 回呼んだのに画面のどこにも出ない」。
        //
        // **帯には 5 行残っていました。**帯は共有の口で、提案は実行体の中。
        // だから「AI は呼んだのに、人には何も無い」という読みにくい形になりました。
        //
        // `send_replace` は**受け手が居なくても値を入れます。**
        // 画面が後から `operation_proposal()` で拾えます。
        let watchers = self.operation_proposal.receiver_count();
        self.operation_proposal.send_replace(Some(proposal));

        // **誰が見ていたかを残す。**
        //
        // 実機（2026-10-23）で「5 回呼んだのに画面に出ない」が起きたとき、
        // **どこで切れたのかを示すものが何も残っていませんでした** ——
        // 帯には AI の行が在り、画面には何も無い。それだけでは切り分けられません。
        //
        // **0 本なら、画面へ押し出す橋が立っていません。**
        // 値は残るので（`send_replace`）、画面を開き直せば拾えます。
        if watchers == 0 {
            self.diag.warn(
                Stage::Exec,
                None,
                "提案を押し出す先が 1 つもありません（画面の橋が立っていない）。\
                 値は控えてあるので、画面を開き直せば出ます"
                    .to_string(),
            );
        } else {
            self.diag.info(
                Stage::Exec,
                None,
                format!("提案を画面へ押し出しました（見ている口 {watchers} 本）"),
            );
        }
        Ok(())
    }

    /// **人が提案を登録する。**`operations.toml` へ追記します。
    ///
    /// **ここを呼べるのは画面だけ**です（MCP には出しません）。
    /// AI がこのファイルを書く道は 1 本もありません（D22 / D27）。
    ///
    /// **登録しても走りません。**走るときは承認の問いを通ります（D42）。
    pub fn register_operation(&self, proposal: &OperationProposal) -> Result<(), EngineError> {
        self.write_operation(proposal, false)
    }

    /// `operations.toml` へ 1 本足す。`remote` は出先で登録したときだけ付けます。
    pub(crate) fn write_operation(
        &self,
        proposal: &OperationProposal,
        remote: bool,
    ) -> Result<(), EngineError> {
        let path = self.operations_path();

        // **いま在るものを読んで、同じ id を 2 つにしない。**
        // 2 つ在ると、どちらが走るのか人が読めません。
        let existing = Operations::load_or_empty(&path)
            .map_err(|error| EngineError::Allowlist(error.to_string()))?;
        if existing.get(&proposal.id).is_some() {
            return Err(EngineError::BadArgument(format!(
                "{} は既に在ります。**上書きしません** —— 直すなら人が {} を開いてください",
                proposal.id,
                path.display()
            )));
        }

        let head = if path.exists() {
            String::new()
        } else {
            // 新しく作るときだけ版を書く。
            "version = 1\n".to_string()
        };
        let block = format!("{head}\n{}", operation_block(proposal, remote));

        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        text.push_str(&block);

        // **書いたものが読めることを、書く前に確かめる。**
        // 読めない一覧は空として扱わない決まりなので（`OperationsError`）、
        // 壊れたファイルを置くと**1 本も走らなくなります。**
        Operations::parse(&text).map_err(|error| EngineError::BadArgument(error.to_string()))?;

        std::fs::write(&path, &text).map_err(|error| {
            EngineError::Allowlist(format!("{} へ書けません: {error}", path.display()))
        })?;

        // 登録できたら提案は下げる。**出したままにすると二度登録されます。**
        self.operation_proposal.send_replace(None);
        Ok(())
    }

    /// **人が提案を断る。**何も書きません。
    pub fn dismiss_proposal(&self) {
        self.operation_proposal.send_replace(None);
    }

    /// **AI が自分の提案を取り下げる**（2026-11-27・別の席からの要望）。何も書きません。
    ///
    /// 提案は 1 件ずつです。要らなくなった提案が残ると、**人が画面で消すまで
    /// 次を出せず**、人が出先だと作業が止まりました。取り下げは人に問う範囲を
    /// **減らすだけ**なので、人の確認は要りません。
    ///
    /// **名指しした id だけを下げます。**待っているものと違えば断ります ——
    /// 別の提案を巻き添えにしないため。**帯に出します**（人の画面から問いが
    /// 消えた理由を、人が読めるように）。
    ///
    /// **「走らせてよいか」の問いも同じ口で下げます**（2026-11-30）。`run_operation` で
    /// 立てた問いが残ると、人が出先で答えられないあいだ画面に残り続けたため。
    /// 下げてよいのは **AI が立てた問いだけ**です（人の押した問いは人のもの）。
    pub async fn withdraw_proposal(&self, actor: Actor, id: &str) -> Result<(), EngineError> {
        let proposal = self
            .operation_proposal
            .borrow()
            .as_ref()
            .map(|held| held.id.clone());
        let request = self
            .operation_request
            .borrow()
            .as_ref()
            .filter(|asked| asked.asked_by == actor)
            .map(|asked| asked.id.clone());
        let is_proposal = proposal.as_deref() == Some(id);
        let is_request = request.as_deref() == Some(id);
        if !is_proposal && !is_request {
            let waiting: Vec<String> = proposal.into_iter().chain(request).collect();
            return Err(EngineError::BadArgument(if waiting.is_empty() {
                format!("`{id}` is not waiting. Nothing you asked is on screen")
            } else {
                format!(
                    "`{id}` is not waiting. What you asked that is on screen: `{}` - withdraw that id",
                    waiting.join("`, `")
                )
            }));
        }

        let told = self
            .show(
                actor,
                &format!("withdraw_proposal `{id}` — 提案を取り下げました"),
            )
            .await;
        if let Err(error) = told {
            self.diag
                .warn(Stage::Exec, None, format!("帯へ出せませんでした: {error}"));
        }
        if is_proposal {
            self.operation_proposal.send_replace(None);
        }
        if is_request {
            self.operation_request.send_replace(None);
        }
        Ok(())
    }

    pub fn operation_request(&self) -> Option<OperationAsk> {
        self.operation_request.borrow().clone()
    }

    pub fn subscribe_operation_request(&self) -> watch::Receiver<Option<OperationAsk>> {
        self.operation_request.subscribe()
    }

    /// いまの宛先での権限の上げ方（D48）。**繋がっていなければ「上げない」。**
    pub async fn elevation(&self) -> Elevation {
        let named = crate::named::current();
        let held = self.held.lock().await;
        named
            .as_ref()
            .or(held.active.as_ref())
            .and_then(|id| held.live.get(id))
            .map(|live| live.elevation)
            .unwrap_or_default()
    }

    /// **繋いだときの上げ方と、いまファイルにある上げ方がずれていたら言う。**
    ///
    /// 読めなければ黙ります —— **一覧が読めないことは別の問題**で、
    /// ここで言い立てると、本当の用事（操作を走らせる）が埋もれます。
    async fn say_if_elevation_drifted(&self) {
        let live = self.elevation().await;
        let Some(id) = self.target_id().await else {
            return;
        };
        let Ok(on_file) = Connections::load_or_empty(&self.connections_path) else {
            return;
        };
        let Some(entry) = on_file.connections.iter().find(|held| held.id == id) else {
            return;
        };
        if !drifted(live, entry.elevation) {
            return;
        }
        let note = drift_note(live, entry.elevation);
        // **帯にも診断にも出します。**帯は人が見ている所、
        // 診断は後から貼る所。どちらか片方だと、片方の人に届きません。
        let _ = self.show(Actor::Human, &note).await;
        self.diag.warn(Stage::Exec, Some(&id), note);
    }

    /// 人が答える（D47）。**答えられるのは人だけ。**
    ///
    /// 許しても、**走らせるのは AI がもう一度呼んだとき**です。
    /// ここで走らせると、人が「許可」を押した瞬間にサーバーが動くことになり、
    /// **帯にも端末にも、誰が起こしたのかが出ません。**
    /// `secret` は **人がその場で入れたパスワードだけ**が入ります（D48）。
    /// **保存しません。**許可の札と一緒に持ち、走った瞬間に捨てます。
    /// 断られたら、その場で捨てます。
    pub async fn answer_operation(
        &self,
        actor: Actor,
        allow: bool,
        secret: Option<String>,
    ) -> Result<(), EngineError> {
        if actor != Actor::Human {
            // **AI が自分へ権限を渡せたら、承認の意味がありません。**
            return Err(EngineError::ConsoleApprovalNeeded);
        }
        // **人が自分で押した。**続けて断られて止めていた「保存したパスワードを使う口」を解きます。
        self.login_person_acted().await;
        self.answer_operation_from(allow, secret.map(Zeroizing::new), SecretFrom::Person)
            .await
    }

    /// **保存したパスワードで、いま出ているパスワード待ちの問いに答える。**
    ///
    /// AI が頼み、人が確かめの窓で［使う］を押したあとに通る道です。
    /// 人が欄に打ったときと違い、**この接続のあいだ覚える所には入れません** ——
    /// 入れると、次からのパスワードの要る操作が、確かめの窓なしで走ります。
    /// 人が確かめたのは、この 1 回だけです。
    pub(crate) async fn answer_operation_with_saved_login(
        &self,
        title: &str,
        secret: &crate::saved_login::LoginSecret,
    ) -> Result<(), EngineError> {
        self.answer_operation_from(
            true,
            Some(Zeroizing::new(secret.expose().to_owned())),
            SecretFrom::SavedLogin { title },
        )
        .await
    }

    async fn answer_operation_from(
        &self,
        allow: bool,
        secret: Option<Zeroizing<String>>,
        from: SecretFrom<'_>,
    ) -> Result<(), EngineError> {
        let Some(asked) = self.operation_request.borrow().clone() else {
            return Ok(());
        };
        let id = asked.id;
        let on = asked.connection;
        let runs = asked.runs;
        self.operation_request.send_replace(None);
        self.remember_answer(&id, &on, allow).await;
        if allow {
            // **人が欄に入れたパスワードは、この接続のあいだ覚えます**（毎回入れさせない）。
            // 保存したパスワードから来たものは、覚えません。
            if let (SecretFrom::Person, Some(typed)) =
                (&from, secret.as_ref().filter(|typed| !typed.is_empty()))
            {
                self.sudo_secrets
                    .lock()
                    .await
                    .insert(on.clone(), typed.to_string());
            }
            let mut approvals = self.operation_approvals.lock().await;
            approvals.push(Approval {
                id: id.clone(),
                connection: on.clone(),
                runs,
                at: Instant::now(),
                secret,
            });
            drop(approvals);
            // **記録に出すのは識別子だけ。**入れたものは 1 バイトも書きません。
            let said = match from {
                SecretFrom::Person => format!("人が {id} を許可しました"),
                SecretFrom::SavedLogin { title } => format!(
                    "AI の頼みで、人が保存したパスワード「{title}」を使うことを許可し、{id} をこの 1 回だけ許可しました\
                     （パスワードは覚えません。次のパスワードの要る操作では、また尋ねます）"
                ),
            };
            self.diag.info(Stage::Exec, Some(&on), said);
        } else {
            // `secret` はここで落ちます（断ったのに残る、を作らない）。
            self.diag
                .info(Stage::Exec, Some(&on), format!("人が {id} を断りました"));
        }
        Ok(())
    }

    /// **今後も許可する**（D47 改・2026-10-26）。いま出ている問いの操作を、その接続で、
    /// 外すまで尋ねずに走らせます。**パスワードの要る問いには付けません**（D48）。
    pub async fn answer_operation_standing(
        &self,
        actor: Actor,
        secret: Option<String>,
    ) -> Result<(), EngineError> {
        if actor != Actor::Human {
            // **AI が自分へ権限を渡せたら、承認の意味がありません。**
            return Err(EngineError::ConsoleApprovalNeeded);
        }
        let Some(asked) = self.operation_request.borrow().clone() else {
            return Ok(());
        };
        let typed = secret.filter(|typed| !typed.is_empty());
        // **パスワードの要る操作も「今後も許可」できます**（2026-11-16・オーナーの指摘）。
        // 1 回入れれば、この接続のあいだ覚えます（ディスクには書きません）。
        if asked.needs_secret
            && typed.is_none()
            && self.sudo_secret(&asked.connection).await.is_none()
        {
            return Err(EngineError::BadArgument(
                "sudo のパスワードを入れてから押してください（1 回入れれば、この接続のあいだ覚えます）"
                    .to_string(),
            ));
        }
        let allowance = StandingAllowance {
            operation: asked.id.clone(),
            connection: asked.connection.clone(),
        };
        {
            let mut standing = self.standing.lock().await;
            if !standing.contains(&allowance) {
                standing.push(allowance);
            }
        }
        // 出ている 1 回分も、そのまま通す（1 回の許可と同じ札を置く）。
        self.answer_operation(Actor::Human, true, typed).await?;
        self.diag.info(
            Stage::Exec,
            Some(&asked.connection),
            format!(
                "人が {} を「今後も許可」しました（外すまで尋ねません）",
                asked.id
            ),
        );
        Ok(())
    }

    /// **期限付きの端末の許可を出す**（2026-11-16）。**出せるのは人だけ。**
    ///
    /// 出し直すと前の許可は置き換わります（同時に持つのは 1 件）。
    /// 上限（[`MAX_CONSOLE_GRANT`]）を超える期限は**縮めずに断ります。**
    ///
    /// 「新しい接続」の許可では、**いま一覧に在る接続を控えて、そこには効かせません。**
    /// 一覧が読めなければ、どれが新しいか決められないので断ります。
    pub async fn console_grant(
        &self,
        actor: Actor,
        scope: GrantScope,
        for_how_long: Duration,
    ) -> Result<(), EngineError> {
        if actor != Actor::Human {
            return Err(EngineError::HumanOnly);
        }
        if for_how_long > MAX_CONSOLE_GRANT {
            return Err(EngineError::GrantTooLong {
                max_hours: MAX_CONSOLE_GRANT.as_secs() / 3600,
            });
        }
        let existing = Connections::load_or_empty(&self.connections_path)
            .map_err(|error| EngineError::Connections(error.to_string()))?
            .connections
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        let grant = ConsoleGrant::new(scope, existing, for_how_long, Instant::now());
        let facts = grant.facts(Instant::now());
        *self.console_grant.lock().await = Some(grant);
        let on = match &facts.scope {
            GrantScope::Connection(id) => Some(id.as_str()),
            GrantScope::NewConnections => None,
        };
        self.diag.info(
            Stage::Exec,
            on,
            format!(
                "人が端末の期限付きの許可を出しました（{}・{} 分）",
                facts.scope.describe(),
                facts.remaining.as_secs() / 60
            ),
        );
        let _ = self.console_grant_changed.send_replace(Some(facts));
        Ok(())
    }

    /// **期限付きの許可を外す。**外せるのは人だけ（AI が外しても何も起きません）。
    pub async fn console_grant_revoke(&self, actor: Actor) {
        if actor != Actor::Human {
            return;
        }
        let removed = self.console_grant.lock().await.take().is_some();
        if removed {
            self.diag
                .info(Stage::Exec, None, "人が端末の期限付きの許可を外しました");
        }
        let _ = self.console_grant_changed.send_replace(None);
    }

    /// いま効いている許可。**期限を過ぎたものは無いのと同じ**に返します。
    pub async fn console_grant_facts(&self) -> Option<GrantFacts> {
        let now = Instant::now();
        let mut slot = self.console_grant.lock().await;
        if slot.as_ref().is_some_and(|grant| !grant.is_live(now)) {
            // 期限切れを片付ける。残しておくと、画面が「出ている」と言い続けます。
            *slot = None;
        }
        slot.as_ref().map(|grant| grant.facts(now))
    }

    /// 許可の変化を受け取る口。
    pub fn subscribe_console_grant(&self) -> watch::Receiver<Option<GrantFacts>> {
        self.console_grant_changed.subscribe()
    }

    async fn console_granted_on(&self, on: &str) -> bool {
        self.console_grant
            .lock()
            .await
            .as_ref()
            .is_some_and(|grant| grant.covers(on, Instant::now()))
    }

    /// 今後も許可している操作の一覧。**画面の設定の枠が出します。**
    pub async fn standing_allowances(&self) -> Vec<StandingAllowance> {
        self.standing.lock().await.clone()
    }

    /// 1 件外す。**外したら、次からまた尋ねます。**
    pub async fn revoke_standing(&self, actor: Actor, operation: &str, connection: &str) {
        let mut standing = self.standing.lock().await;
        let before = standing.len();
        standing.retain(|held| !(held.operation == operation && held.connection == connection));
        let removed = before != standing.len();
        drop(standing);
        // **まだ使われていない 1 回分も引き取る。**外したのに 1 回走る、を作らない。
        self.operation_approvals
            .lock()
            .await
            .retain(|held| !(held.id == operation && held.connection == connection));
        if removed {
            self.diag.info(
                Stage::Exec,
                (!connection.is_empty()).then_some(connection),
                format!("{}が {operation} の「今後も許可」を外しました", who(actor)),
            );
        }
    }

    /// 全部外す。**［AI を止める］で呼びます。**
    pub async fn revoke_all_standing(&self, actor: Actor) {
        let mut standing = self.standing.lock().await;
        let count = standing.len();
        standing.clear();
        drop(standing);
        // **まだ使われていない許可も全部引き取る**（止めたのに 1 回走る、を作らない）。
        self.operation_approvals.lock().await.clear();
        // 覚えた sudo のパスワードも捨てます（止めたのに上がれる、を作らない）。
        self.sudo_secrets.lock().await.clear();
        // **保存したパスワードを使ってよいかの問いも、断って下ろす。**伏せるために覚えた字も忘れます。
        self.stop_saved_logins().await;
        if count > 0 {
            self.diag.info(
                Stage::Exec,
                None,
                format!(
                    "{}が「今後も許可」を全部外しました（{count} 件）",
                    who(actor)
                ),
            );
        }
    }

    /// **状態を変える操作を走らせる**（D45 / D47）。
    ///
    /// **AI が渡せるのは id だけ**（D3）。走るのは人が `operations.toml` へ
    /// 書いた文字列そのもので、**AI が組み立てる余地はありません。**
    ///
    /// **人が許可するまで走りません。**1 回目は問いを立てて断り、
    /// 人が答えたあとにもう一度呼ばれると走ります（D42 と同じ形）。
    pub async fn run_operation(&self, actor: Actor, id: &str) -> Result<Ran, EngineError> {
        self.run_operation_with(actor, id, None).await
    }

    /// [`Self::run_operation`] に、`{file}` へ入れるパスを添える（2026-11-16）。
    ///
    /// 渡せるのは**書き込み先（AI が書ける所）の下のパスだけ**で、引用符で包んで埋めます。
    /// 「AI が置いたバッチを試しに回して、cron に載せる」を、バッチごとに
    /// 人が操作を書き足さずに済ませるためです。
    pub async fn run_operation_with(
        &self,
        actor: Actor,
        id: &str,
        file: Option<&str>,
    ) -> Result<Ran, EngineError> {
        let listed = self.operations()?;
        let Some(operation) = listed.get(id) else {
            return Err(self.refuse_operation(actor, id, &listed).await);
        };
        let run = self.operation_command(operation, file).await?;

        // **どうやって権限を得るか**（D48 / Issue #19）。
        //
        // `operations.toml` は「**どのコマンドを走らせてよいか**」を解きますが、
        // 「**どうやって権限を得るか**」は解いていませんでした。実機の指摘:
        //
        // > **AI 側から root 領域を読む道が、現時点でゼロです。**
        //
        // 上げ方は**接続ごとに人が書きます**。`sudo` で始まらないものは
        // 何も変わりません（`Elevation::None` なら、そもそも 1 文字も変わりません）。
        let how = self.elevation().await;
        let raised = elevated(&run, how);
        // **どの接続で走るか。**問いにも診断にも載せます（2 本開いていると割れなかった）。
        let on = self.target_id().await.unwrap_or_default();

        // **書き換えたのに効いていない、を黙らない**（実機の報告・2026-10-23）。
        //
        // 上げ方は**繋いだ時点の値**です（`Live::elevation`）。
        // 接続中に `connections.toml` を書き換えても効きません ——
        // 効くと、人が画面で見ている状態と食い違うからです。
        //
        // **仕様としては意図どおりですが、そう言う所が 1 つもありませんでした。**
        // 実機で `become = "ask"` を足したのに `-S` が付かずに走り、
        // sudo が「パスワードを読み取るために端末が必要です」と返しました。
        // **人からは「書いたのに効かない」です。**
        //
        // **走らせる直前に言います。**人が困るのはここなので。
        self.say_if_elevation_drifted().await;

        // **回数で止まる。**暴走しても、ここで止まります。
        //
        // 数えるのは**走った回数**であって、許可の枚数ではありません。
        // 同じ入れ物で数えていた頃は、**札が走るときに消えるので 1 件も残らず、
        // 上限が一度も効いていませんでした**（`the_hourly_ceiling_actually_stops_it`）。
        let mut runs = self.operation_runs.lock().await;
        runs.retain(|(_, at)| at.elapsed() < CEILING_WINDOW);
        let lately = runs.iter().filter(|(held, _)| held == id).count() as u32;
        drop(runs);

        // 人はいつでも走らせられます。**上限と承認は AI にかかります。**
        // **`>=` です。**`>` だと 1 回ぶん多く走ります
        // （`max_per_hour = 1` で 2 回走れてしまう）。
        if actor != Actor::Human && lately >= operation.max_per_hour {
            self.diag.error(
                Stage::Exec,
                Some(&on),
                format!("{id} は 1 時間に {} 回までです", operation.max_per_hour),
                "時間を空けるか、人に operations.toml を見直してもらってください",
            );
            return Err(EngineError::OperationCeiling {
                id: id.to_owned(),
                max_per_hour: operation.max_per_hour,
            });
        }

        // **札を取るのは、承認が要るときか、秘密が要るとき。**
        // 人が自分で走らせるだけなら、承認も秘密も間に挟みません。
        // **覚えている sudo のパスワード**（この接続で、人が前に入れたもの）。
        let remembered = if raised.needs_secret {
            self.sudo_secret(&on).await
        } else {
            None
        };
        let secret_missing = raised.needs_secret && remembered.is_none();
        let mut approval = if actor != Actor::Human || secret_missing {
            self.take_operation_approval(id, &on, &raised.command).await
        } else {
            None
        };
        // **今後も許可**（D47 改）。その接続の分だけ。パスワードの要る操作は、
        // 覚えているときだけ（覚えていなければ欄を出して 1 回入れてもらう）。
        if approval.is_none() && actor != Actor::Human && !secret_missing {
            let standing = self.standing.lock().await.contains(&StandingAllowance {
                operation: id.to_owned(),
                connection: on.clone(),
            });
            if standing {
                self.diag.info(
                    Stage::Exec,
                    Some(&on),
                    format!("{id} を「今後も許可」に基づいて走らせます"),
                );
                approval = Some(Approval {
                    id: id.to_owned(),
                    connection: on.clone(),
                    runs: raised.command.clone(),
                    at: Instant::now(),
                    secret: None,
                });
            }
        }

        // **問いを立てるのは 2 つの場合。**
        //
        // 1. AI が許可を貰っていない（D45）
        // 2. **パスワードが要るのに、持っていない**（D48）——
        //    人が自分で走らせるときも同じです。**製品はパスワードを作れません。**
        //    ここで通すと、`sudo -S` に空を渡して落ちるだけで、
        //    **人には打ち込む場所が 1 つも出ません。**
        if approval.is_none() && (actor != Actor::Human || secret_missing) {
            // 画面へ出すのは、**上げ方を当てはめたあとの、実際に打つ文字列**です。
            // 覚えているなら、欄は出しません（毎回入れさせない）。
            self.forget_answer().await;
            self.operation_request.send_replace(Some(OperationAsk {
                id: operation.id.clone(),
                runs: raised.command.clone(),
                needs_secret: secret_missing,
                connection: on.clone(),
                asked_by: actor,
            }));
            self.diag.info(
                Stage::Exec,
                Some(&on),
                format!("{id} を走らせてよいか、人に尋ねています"),
            );
            return Err(EngineError::OperationApprovalNeeded {
                id: id.to_owned(),
                connection: on,
                needs_secret: secret_missing,
            });
        }

        // **`-S` を付けたら、標準入力を必ず閉じます。**
        //
        // 秘密が無くても `Some("")` を渡します。渡さないと `sudo -S` は
        // **入力を待ったまま返ってきません**（exec に端末はありません）。
        // 空で閉じれば、その場で「パスワードがありません」と落ちて人に伝わります。
        let fed = raised.needs_secret.then(|| {
            let typed = approval
                .and_then(|held| held.secret)
                .or(remembered.map(Zeroizing::new))
                .unwrap_or_default();
            // sudo は 1 行として読みます。**改行が無いと待ち続けます。**
            format!("{}\n", typed.as_str())
        });

        // **「届かなかった」と「通らなかった」を分ける**（2026-09-25）。
        //
        // 実機でこれに 1 往復まるごと使いました。`sudo -S` は 1 回目が通らないと
        // **もう一度読みに行き**、閉じた入力で EOF に当たります。だから ——
        //
        // ```
        // 空を食わせた      残念、また試してください。／ パスワードが与えられませんでした
        // 違う字を食わせた  **まったく同じ 3 行**
        // ```
        //
        // **サーバーの返事だけでは区別が付きません。**こちら側で分けます。
        //
        // **長さは書きません。**診断ログは**人が issue へそのまま貼る前提の物**で
        // （接続先を入れない作りもそのため）、**書くとパスワードの長さが
        // 公開の場へ出ます。**有無だけで、知りたいこと（届いたか）は分かれます。
        if let Some(fed) = fed.as_deref() {
            // 末尾の改行はこちらが足したもの。**中身が在るかだけを見ます。**
            if fed.trim_end_matches('\n').is_empty() {
                self.diag.warn(
                    Stage::Exec,
                    Some(&on),
                    format!("{id} へ渡す秘密が空でした（人が入れたものが届いていません）"),
                );
            } else {
                self.diag
                    .info(Stage::Exec, Some(&on), format!("{id} へ秘密を渡しました"));
            }
        }

        // **走る直前に数える。**走ってから数えると、失敗した分が数に入りません
        // （失敗もサーバーへは届いています）。
        self.record_operation_run(id).await;

        // 帯へは `exec` が `$ ...` を出します。**二重に出しません。**
        // **入れたものは帯にも画面にも出ません**（`exec_with_stdin` の約束）。
        let ran = self
            .exec_with_stdin(actor, &raised.command, fed.as_deref())
            .await?;

        // **「sudo が無い」を「パスワードが違う」に見せない**（2026-09-25）。
        //
        // 実運用で 3 時間溶けました。**この製品は `sudo` しか組み立てません。**
        // `su -` で運用しているサーバーでは `operations.toml` は届かないのに、
        // 返ってくる字は「パスワードが与えられませんでした」です。
        // **人も AI も入れ直しにかかり、永久に通りません。**
        // **sudo に断られたら、覚えたパスワードを捨てます。**違うものを
        // 毎回食わせ続けると、サーバー側で締め出されます。次は欄を出して聞き直します。
        if raised.needs_secret
            && !ran.succeeded()
            && sudo_refused_password(&ran.err)
            && self.sudo_secrets.lock().await.remove(&on).is_some()
        {
            self.diag.warn(
                Stage::Exec,
                Some(&on),
                format!(
                    "{id}: sudo がパスワードを受け付けませんでした。覚えていたものを捨てたので、次は入れ直してもらいます"
                ),
            );
        }

        if !ran.succeeded() && sudo_is_unavailable(&ran.err) {
            self.diag.warn(
                Stage::Exec,
                Some(&on),
                format!(
                    "{id}: このサーバーは sudo を使えないようです。                     パスワードの問題ではありません（`su -` 運用なら端末から上げてください）"
                ),
            );
        }

        // **become を書いていない接続で、sudo がパスワードを欲しがった**（実機・2026-10-26）。
        //
        // 既定の「上げない」は正しい（NOPASSWD ならそのまま通る）。ただ、パスワードの
        // 要る sudo だと人の画面に欄は出ず、「許可したのに通らない」だけが残りました。
        // **直す所（connections.toml の become）を、ここで名指しします。**
        if !ran.succeeded() && sudo_needs_become(&operation.run, how, &ran.err) {
            // **進めなかったこと**なので error。次に何をすればよいかを必ず添える。
            self.diag.error(
                Stage::Exec,
                Some(&on),
                format!(
                    "{id}: sudo がパスワードを求めましたが、この接続には become が書かれていません"
                ),
                "connections.toml のこの接続に become = \"ask\" を書いて繋ぎ直すと、\
                 許可のときにパスワードの欄が出ます（NOPASSWD の sudoers なら become = \"sudoers\"）",
            );
        }

        Ok(ran)
    }

    /// 許可を 1 枚ぶん使う。**使い切りです**（許可 1 回につき 1 回だけ走る）。
    ///
    /// **秘密も札と一緒に出ていきます。**残すと、人が見ていない間に
    /// 何度でも権限を上げられます。
    async fn take_operation_approval(
        &self,
        id: &str,
        connection: &str,
        runs: &str,
    ) -> Option<Approval> {
        let mut approvals = self.operation_approvals.lock().await;
        // **古い札は、取る前に捨てます。**抱えている秘密ごと落とすため、
        // 「取れなかった」より先に**必ずここを通します。**
        approvals.retain(|held| held.at.elapsed() < APPROVAL_LIVES_FOR);
        // **許した接続でだけ使う。**許したあとで宛先が移ったら、移った先では問い直す。
        let at = approvals
            .iter()
            .position(|held| held.id == id && held.connection == connection && held.runs == runs)?;
        Some(approvals.remove(at))
    }

    /// 実際に打つ文字列を決める。`{file}` の操作なら、渡されたパスを確かめて埋めます。
    async fn operation_command(
        &self,
        operation: &sshboard_readonly::Operation,
        file: Option<&str>,
    ) -> Result<String, EngineError> {
        let id = &operation.id;
        match (operation.takes_file(), file) {
            (false, None) => Ok(operation.run.clone()),
            (false, Some(_)) => Err(EngineError::BadArgument(format!(
                "{id} はファイルを取りません（run に {{file}} がありません）。file を付けずに呼んでください"
            ))),
            (true, None) => Err(EngineError::BadArgument(format!(
                "{id} は file が要ります（書き込み先の下のパスを 1 つ）"
            ))),
            (true, Some(path)) => {
                self.check_operation_file(path).await?;
                Ok(operation.with_file(path))
            }
        }
    }

    /// `{file}` に渡されたパスが、**いまの書き込み先の下か**。外なら断ります。
    async fn check_operation_file(&self, path: &str) -> Result<(), EngineError> {
        if let Some(word) = sshboard_readonly::never_allowed(path) {
            return Err(EngineError::BadArgument(format!(
                "{path} は渡せません（{word} を含みます）"
            )));
        }
        // 書き込み先は繋いだままでも足し引きされる（0.1.48）。**いまの値で見ます。**
        self.sync_write_scopes().await;
        let session = self.session().await?;
        let outside = |refusal: sshboard_ssh::Refusal| {
            EngineError::BadArgument(format!(
                "{path} は書き込み先の下ではありません。file に渡せるのは、\
                 AI が書ける所（この接続の書き込み先）のパスだけです（{refusal}）"
            ))
        };
        session.write_scope().permits_dir(path).map_err(outside)?;
        // **綴りが中でも、リンクなら走るのは外の物。**サーバーに解かせてから、もう一度見ます。
        match session.confirm_inside_write_scope(path).await {
            Ok(()) => Ok(()),
            Err(sshboard_ssh::SshError::WriteRefused(refusal)) => Err(outside(refusal)),
            Err(other) => Err(other.into()),
        }
    }

    /// この接続で覚えている sudo のパスワード（無ければ None）。
    async fn sudo_secret(&self, connection: &str) -> Option<String> {
        self.sudo_secrets.lock().await.get(connection).cloned()
    }

    /// **走ったことを記録する。**`max_per_hour` はこれを数えます。
    async fn record_operation_run(&self, id: &str) {
        let mut runs = self.operation_runs.lock().await;
        runs.push((id.to_owned(), Instant::now()));
    }

    pub async fn run_readonly(&self, actor: Actor, id: &str) -> Result<Ran, EngineError> {
        let allowlist = self.allowlist()?;

        let Some(command) = allowlist.get(id) else {
            return Err(self.refuse_readonly(actor, id, &allowlist).await);
        };

        // 帯へは `exec` が `$ ...` を出します。**二重に出しません。**
        self.exec(actor, &command.run).await
    }

    /// 診断へ注意を 1 行（点検の側から使う）。
    pub(crate) fn diag_warn(&self, text: String) {
        self.diag.warn(Stage::Exec, None, text);
    }

    pub(crate) fn check_memory(&self) -> &crate::checks::CheckMemory {
        &self.checks
    }

    fn allowlist(&self) -> Result<Allowlist, EngineError> {
        Allowlist::load_or_empty(&self.readonly_path())
            .map_err(|error| EngineError::Allowlist(error.to_string()))
    }

    /// 断って、**断ったことを残す**（D3 追記）。
    ///
    /// 記録できなくても帯へ出せなくても、**断るのは断ります。**
    /// 「記録できないから通す」が、ここでいちばんやってはいけない転び方です。
    async fn refuse_readonly(&self, actor: Actor, id: &str, allowlist: &Allowlist) -> EngineError {
        // **「まだ誰も書いていない」と「書いてあるが、その id が無い」を分ける**
        // （2026-09-27）。
        //
        // この製品の `readonly.toml` は、7 日たっても 1 行も書かれていません。
        // 設計の順（**推測で書かず、断った記録を見て人が足す**）は正しいのに、
        // **断り文が 1 種類しか無いので、人には次の一手が出ていませんでした。**
        //
        // 今日 2 回直したのと同じ形です ——
        // 「秘密が届かなかった／通らなかった」「sudo が無い／パスワードが違う」。
        // **違う原因が同じ字になっていると、人は必ず違う側を直します。**
        let where_to_write = self.readonly_path();
        if allowlist.is_empty() {
            self.diag.error(
                Stage::Exec,
                None,
                format!("`{id}` を断りました。**許可リストには、まだ 1 本も書かれていません**"),
                &format!(
                    "{} に書いてください。**製品は既定を 1 本も持ちません**（D3）—— 何を許すかは、人が書いた一覧だけが決めます",
                    where_to_write.display()
                ),
            );
        } else {
            // **在るものを見せる。**打ち間違いなら、これで気づけます。
            let have = allowlist
                .commands()
                .iter()
                .map(|command| command.id.as_str())
                .collect::<Vec<_>>()
                .join(" , ");
            self.diag.error(
                Stage::Exec,
                None,
                format!("`{id}` は許可リストに在りません（在るもの: {have}）"),
                &format!(
                    "打ち間違いでなければ、{} へ足してください",
                    where_to_write.display()
                ),
            );
        }

        if let Err(error) = Refusals::at(self.readonly_refusals_path()).record(actor, id) {
            // 握り潰さない。**記録が落ちたこと自体が、許可リストの育ち方に効く。**
            self.diag.error(
                Stage::Exec,
                None,
                format!("断った記録を残せませんでした: {error}"),
                "readonly-refused.log を置くディレクトリの権限を確かめてください",
            );
        }

        let told = self
            .show(
                actor,
                &format!("run_readonly `{id}` — 許可リストに無いので断りました"),
            )
            .await;
        if let Err(error) = told {
            self.diag
                .warn(Stage::Exec, None, format!("帯へ出せませんでした: {error}"));
        }

        EngineError::NotAllowed { id: id.to_owned() }
    }

    /// 知らない操作を断る。**`readonly.toml` の断り文を使い回さない**（2026-09-27）。
    ///
    /// ここは `operations.toml` の側です。前は `refuse_readonly` をそのまま
    /// 呼んでいたので、**書く先が違うファイルとして案内されていました** ——
    /// 「`readonly.toml` に書いてください」と言われた人は、
    /// **正しい所へ書いても直らない**ところへ行きます。
    ///
    /// 記録も `readonly-refused.log` へ落ちていました。**別のものとして残します。**
    async fn refuse_operation(&self, actor: Actor, id: &str, listed: &Operations) -> EngineError {
        let where_to_write = self.operations_path();
        if listed.is_empty() {
            self.diag.error(
                Stage::Exec,
                None,
                format!("`{id}` を断りました。**操作の一覧には、まだ 1 本も書かれていません**"),
                &format!(
                    "{} に書いてください。**製品は既定を 1 本も持ちません**（D45）",
                    where_to_write.display()
                ),
            );
        } else {
            let have = listed
                .all()
                .iter()
                .map(|operation| operation.id.as_str())
                .collect::<Vec<_>>()
                .join(" , ");
            self.diag.error(
                Stage::Exec,
                None,
                format!("`{id}` は操作の一覧に在りません（在るもの: {have}）"),
                &format!(
                    "打ち間違いでなければ、{} へ足してください",
                    where_to_write.display()
                ),
            );
        }

        if let Err(error) = Refusals::at(self.operations_refusals_path()).record(actor, id) {
            self.diag.error(
                Stage::Exec,
                None,
                format!("断った記録を残せませんでした: {error}"),
                "operations-refused.log を置くディレクトリの権限を確かめてください",
            );
        }

        // **帯にも書く場所を出す**（実運用の報告・2026-10-23）。
        //
        // それまで断りは**診断にしか出ていませんでした** —— 人が開かないタブです。
        // 帯は端末の横に常設されたので（UI 案・3 列）、**そこに出れば人は見ます。**
        //
        // 本番で起きたのはこれです —— 人は書く場所を探して見つけられず、
        // **操作が画面の外で行われ、記録も残りませんでした。**
        let told = self
            .show(
                actor,
                &format!(
                    "run_operation `{id}` — 断りました（{}）。**既定は空です。書くのは人です**: {}",
                    if listed.is_empty() {
                        "まだ 1 本も書かれていません"
                    } else {
                        "一覧に在りません"
                    },
                    where_to_write.display()
                ),
            )
            .await;
        if let Err(error) = told {
            self.diag
                .warn(Stage::Exec, None, format!("帯へ出せませんでした: {error}"));
        }

        EngineError::OperationNotAllowed {
            id: id.to_owned(),
            path: where_to_write.display().to_string(),
            empty: listed.is_empty(),
        }
    }

    // --- 用途別の読み取り（D3） ---------------------------------------------
    //
    // **AI はコマンドを組み立てません。**組み立てるのは `probes`、走らせるのはここ。
    // 引数を取るものは、**サーバーへ行く前に**足りているかを見ます。

    /// 空き容量。
    pub async fn disk_usage(&self, actor: Actor) -> Result<Ran, EngineError> {
        self.exec(actor, &crate::probes::disk_usage()).await
    }

    /// プロセス一覧。
    pub async fn process_list(&self, actor: Actor) -> Result<Ran, EngineError> {
        self.exec(actor, &crate::probes::process_list()).await
    }

    /// listen しているポート。
    pub async fn network_listen(&self, actor: Actor) -> Result<Ran, EngineError> {
        self.exec(actor, &crate::probes::network_listen()).await
    }

    /// サービスの状態。**名前は囲われます**（`probes`）。
    pub async fn service_status(&self, actor: Actor, name: &str) -> Result<Ran, EngineError> {
        let command = crate::probes::service_status(name)
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        self.exec(actor, &command).await
    }

    /// いくつかのサービスの自動起動（is-enabled）と稼働（is-active）。**名前は囲われます**（`probes`）。
    pub async fn services_overview(
        &self,
        actor: Actor,
        names: &[String],
    ) -> Result<Ran, EngineError> {
        let command = crate::probes::services_overview(names)
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        self.exec(actor, &command).await
    }

    /// ログの末尾。**追いかけません**（追うのは [`Engine::follow`]）。
    pub async fn read_log(&self, actor: Actor, path: &str, lines: u32) -> Result<Ran, EngineError> {
        let command = crate::probes::read_log(path, lines)
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        self.exec(actor, &command).await
    }

    /// 名前で探す。**深さと件数を切ります**（切らないと返ってこない）。
    pub async fn search_names(
        &self,
        actor: Actor,
        root: &str,
        pattern: &str,
        hits: u32,
    ) -> Result<Ran, EngineError> {
        let command = crate::probes::search_names(root, pattern, hits)
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        self.exec(actor, &command).await
    }

    /// 中身で探す。**バイナリは飛ばします**（混ぜると端末が壊れる）。
    pub async fn search_content(
        &self,
        actor: Actor,
        root: &str,
        pattern: &str,
        hits: u32,
    ) -> Result<Ran, EngineError> {
        let command = crate::probes::search_content(root, pattern, hits)
            .map_err(|missing| EngineError::BadArgument(missing.to_string()))?;
        self.exec(actor, &command).await
    }

    /// 何が入っていて、どの版か。**入っていないことは異常ではありません。**
    pub async fn runtime_versions(&self, actor: Actor) -> Result<Ran, EngineError> {
        self.exec(actor, &crate::probes::runtime_versions()).await
    }

    /// ログを追う。**GUI へは生・MCP へは素**（Issue 005）。
    pub async fn follow(&self, actor: Actor, path: &str, lines: u32) -> Result<(), EngineError> {
        let session = self.session().await?;
        // **その接続の出力へ。**別の接続の画面へ混ぜない（D60）。
        let stream = self.stream().await;
        Ok(session.follow(actor, path, lines, stream).await?)
    }

    // --- 書き込み（D22） ----------------------------------------------------

    pub async fn ensure_dir(&self, actor: Actor, path: &str) -> Result<(), EngineError> {
        self.sync_write_scopes().await;
        Ok(self.session().await?.ensure_dir(actor, path).await?)
    }

    pub async fn upload_bytes(
        &self,
        actor: Actor,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, EngineError> {
        self.sync_write_scopes().await;
        let session = self.session().await?;
        match session.upload(actor, path, bytes).await {
            Ok(written) => {
                self.note_transfer(actor, Direction::Up, path, written, Outcome::Done)
                    .await;
                Ok(written)
            }
            Err(error) => {
                // **止めたことを残す。**それまでは帯の 1 行に埋もれていて、
                // **柵の外へ書こうとして断られたことが、並べて読めませんでした。**
                self.note_transfer(
                    actor,
                    Direction::Up,
                    path,
                    0,
                    Outcome::Refused {
                        why: error.to_string(),
                    },
                )
                .await;
                Err(error.into())
            }
        }
    }

    /// ファイルを 1 つ別の名前へ（Issue #27）。**移動元・移動先とも囲いの中だけ。**
    pub async fn rename_file(&self, actor: Actor, from: &str, to: &str) -> Result<(), EngineError> {
        self.sync_write_scopes().await;
        Ok(self.session().await?.rename_file(actor, from, to).await?)
    }

    /// ファイルを 1 つ消す（Issue #27）。**囲いの中だけ・ディレクトリは消さない。**
    pub async fn remove_file(&self, actor: Actor, path: &str) -> Result<(), EngineError> {
        self.sync_write_scopes().await;
        Ok(self.session().await?.remove_file(actor, path).await?)
    }

    /// ファイルの権限を変える。**人の画面だけ**（AI は SSH の層で断る）。
    pub async fn set_permissions(
        &self,
        actor: Actor,
        path: &str,
        mode: u32,
    ) -> Result<(), EngineError> {
        Ok(self
            .session()
            .await?
            .set_permissions(actor, path, mode)
            .await?)
    }

    /// 1 件控える。**中身も秘密も持ちません**（名前と大きさだけ）。
    async fn note_transfer(
        &self,
        actor: Actor,
        direction: Direction,
        what: &str,
        bytes: u64,
        outcome: Outcome,
    ) {
        let line = {
            let mut held = self.transfers.lock().await;
            held.record(actor, direction, what, bytes, outcome)
        };
        // **同上**（`send` だと受け手 0 本で消えます）。転送の行も今日入れた分で、
        // 同じ書き方をしていました。
        self.transfer_feed.send_replace(Some(line));
    }

    /// 控え。**新しいものが後ろ。**
    pub async fn transfers(&self) -> Vec<Transfer> {
        self.transfers.lock().await.all()
    }

    pub fn subscribe_transfers(&self) -> watch::Receiver<Option<Transfer>> {
        self.transfer_feed.subscribe()
    }

    /// 手元のファイルを 1 つ上げる。
    ///
    /// **中身をここで読みます。**巨大なファイルは丸ごとメモリに載ります。
    /// 分割送信が要る大きさに当たったら、そのとき実測して直します（YAGNI）。
    pub async fn upload_file(
        &self,
        actor: Actor,
        local: &Path,
        remote: &str,
    ) -> Result<u64, EngineError> {
        // **AI には、手元の秘密を読ませない**（鍵・接続一覧・合言葉）。読む前に場所で断り、
        // 読んだあとに中身で断ります。人は縛りません。
        if actor != Actor::Human {
            let guarded = crate::local_guard::guarded_dirs(&self.connections_path);
            crate::local_guard::refuse_guarded_path(local, &guarded).map_err(EngineError::Local)?;
        }
        let bytes = tokio::fs::read(local)
            .await
            .map_err(|error| EngineError::Local(format!("{}: {error}", local.display())))?;
        if actor != Actor::Human {
            crate::local_guard::refuse_private_key(local, &bytes).map_err(EngineError::Local)?;
        }
        self.upload_bytes(actor, remote, &bytes).await
    }

    // --- ダウンロード（サーバー → 手元） ------------------------------------

    /// サーバーのファイルを 1 つ手元へ落とす。
    ///
    /// **囲い（D22）はかかりません。**囲いが守るのは*サーバー*で、
    /// ここで書き換わるのは*手元*だからです。代わりに
    /// [`OnConflict`] が、**人の手元を黙って上書きしないこと**を守ります。
    ///
    /// **中身をここで全部メモリに載せます。**上げる側と同じ制限で、
    /// 分割して落とす必要のある大きさに当たったら、そのとき実測して直します（YAGNI）。
    pub async fn download_file(
        &self,
        actor: Actor,
        remote: &str,
        local: &Path,
        on_conflict: OnConflict,
    ) -> Result<u64, EngineError> {
        // **サーバーへ行く前に落とし先を確かめる。**
        // 断ったのに帯へ 1 行出た、が起きない（上げる側の `allow_write` と同じ順番）。
        check_destination(local, on_conflict)?;

        let bytes = self.read_file(actor, remote).await?;
        // ここまで来て初めて手元へ書く。**落ちてこなかったのに 0 バイトが残る、を作らない。**
        tokio::fs::write(local, &bytes)
            .await
            .map_err(|error| EngineError::Local(format!("{}: {error}", local.display())))?;
        let written = bytes.len() as u64;
        self.note_transfer(actor, Direction::Down, remote, written, Outcome::Done)
            .await;
        Ok(written)
    }

    // --- 接続一覧 -----------------------------------------------------------

    /// **繋いだままの接続の書き込み範囲を、いまの `connections.toml` に合わせる。**
    ///
    /// 範囲を繋いだときの写しで持つと、一覧では足した場所が見えているのに
    /// AI の書き込みは断られ続け、**外した場所には書けたまま**になります。
    /// 判定の直前と、人へ許可の一覧を見せる直前に呼びます。
    ///
    /// 一覧が読めない・接続が消えた・指定が不正なときは**書けない側**に倒し、
    /// **範囲が変わったときだけ**記録に残します（呼ぶたびに同じ行を積まない）。
    async fn sync_write_scopes(&self) {
        let loaded = Connections::load_or_empty(&self.connections_path)
            .map_err(|error| format!("接続一覧を読めません: {error}"));
        let mut held = self.held.lock().await;
        let mut changed = false;
        for (id, live) in held.live.iter_mut() {
            let (scope, why_denied) = match current_write_scope(id, loaded.as_ref()) {
                Ok(scope) => (scope, None),
                Err(why) => (WriteScope::Denied, Some(why)),
            };
            if live.session.write_scope() == scope {
                continue;
            }
            if let Some(why) = why_denied {
                self.diag.error(
                    Stage::Registry,
                    Some(id),
                    format!("{why}。AI の書き込みを止めました"),
                    "connections.toml を直すと、繋ぎ直さずに戻ります",
                );
            }
            live.opened.write.ai_roots = scope.roots().to_vec();
            live.session.set_write_scope(scope);
            changed = true;
        }
        if !changed {
            return;
        }
        let all = held.live.values().map(|l| l.opened.clone()).collect();
        drop(held);
        let _ = self.changed.send_replace(all);
    }

    fn entry(&self, id: &str) -> Result<ConnectionEntry, EngineError> {
        let connections = Connections::load_or_empty(&self.connections_path)
            .map_err(|error| EngineError::Connections(error.to_string()))?;
        connections
            .get(id)
            .cloned()
            .ok_or_else(|| EngineError::UnknownConnection(id.to_owned()))
    }

    /// ログインのパスワードを、その場の入力か OS ストアから引く。
    ///
    /// **人がその場で入れたものが最優先。**鍵のパスフレーズと同じ扱いです。
    /// **製品はパスワードを持ちません**（D11）。ここは通り抜けるだけです。
    fn password_for(&self, entry: &ConnectionEntry, typed: Option<&str>) -> Option<String> {
        if let Some(typed) = typed {
            if !typed.is_empty() {
                return Some(typed.to_string());
            }
        }
        let reference = entry.keyring_password_ref.as_ref()?;
        self.stored_secret(&entry.id, "パスワード", reference)
    }

    /// **預けた秘密を引く。引けなかったら、そう書く**（2026-10-04）。
    ///
    /// ここは `.ok()` で握り潰していました。**OS のストアが拒んでも、
    /// 項目が消えていても、何も残らずに人へ問いが出ます。**
    /// 人から見れば「チェックを入れたのに毎回聞かれる」で、**理由がどこにも無い。**
    ///
    /// 実運用の報告（2026-10-04）——
    ///
    /// > doko005 に繋ぐたびに鍵のパスフレーズを手で入れています
    ///
    /// 預ける口も引く口も v0.1.16 から在ります。**引けていないなら、
    /// それが分かるようにしておく**のが先です（Issue #10 の教訓）。
    ///
    /// **値は 1 バイトも記録しません**（D14）。出すのは識別子と参照名だけ ——
    /// 参照名は `passphrase:<識別子>` の形で、**接続先は入りません**（PRD §8）。
    fn stored_secret(&self, id: &str, kind: &str, reference: &str) -> Option<String> {
        match SecretStore::new(KEYRING_SERVICE).get(reference) {
            Ok(value) if !value.is_empty() => Some(value),
            Ok(_) => {
                self.diag.error(
                    Stage::Auth,
                    Some(id),
                    format!("預けた{kind}が空でした（{reference}）"),
                    "画面で預け直してください（空のまま預けると、参照だけが残ります）",
                );
                None
            }
            Err(error) => {
                self.diag.error(
                    Stage::Auth,
                    Some(id),
                    format!(
                        "預けた{kind}を OS の資格情報ストアから引けません（{reference}・{error}）"
                    ),
                    "画面で預け直してください。別の PC で書き出した接続一覧を読み込むと、\
                     参照だけが来て中身はこの PC に無い、という形になります",
                );
                None
            }
        }
    }

    /// 認証のやり方を決める。**秘密はここでしか触りません**（D11 / D14）。
    fn auth_for(
        &self,
        entry: &ConnectionEntry,
        passphrase: Option<String>,
    ) -> Result<Auth, EngineError> {
        let Some(path) = entry.key_path.clone() else {
            // 鍵の指定が無い。**パスワードを預けているなら、そちらで繋ぐ。**
            //
            // 以前はここで無条件に ssh-agent へ落としており、
            // **agent に該当の鍵が無いと、そこで行き止まり**でした（実機で踏んだ）。
            // 鍵より弱くても、**この製品が置き換える相手（WinSCP / Tera Term）の
            // 利用者の多くはパスワードで繋いでいます**（PRD §0-4）。
            if let Some(password) = self.password_for(entry, passphrase.as_deref()) {
                return Ok(Auth::Password { password });
            }
            return Ok(Auth::Agent);
        };

        // 人がその場で入れたものが最優先。無ければ OS ストアの参照名から引く。
        // **引けなかったら記録に残します** —— 黙って人へ問い直すと、
        // 「チェックを入れたのに毎回聞かれる」の理由がどこにも無くなります。
        let stored = match (&passphrase, &entry.keyring_passphrase_ref) {
            (Some(_), _) => None,
            (None, Some(reference)) => self.stored_secret(&entry.id, "パスフレーズ", reference),
            (None, None) => None,
        };

        // **中身で判定する**（D28）。拡張子は当てにならない —
        // `*.tera.ppk` の中身が OpenSSH 秘密鍵だった、が実際に在った。
        let facts = inspect_key_at(&path);
        if !facts.usable() {
            // **繋ぐ前に落ちたことを残す**（Issue #13）。
            //
            // ここには `self.diag` の呼び出しが 1 つもありませんでした。
            // しかも `connect` はこの判定を **SSH を張るより前**に行うので、
            // `reach` / `host-key` / `auth` の行も 1 本も出ません。
            // 実機で `diagnostics` が `{"events":[],"kept":0}` を返したのは、
            // **書く場所が無かった**からです。
            //
            // **鍵のパスは入れません**（PRD §8）。出すのは識別子と、読めた形式まで。
            self.diag.error(
                Stage::Auth,
                Some(&entry.id),
                format!(
                    "鍵として使えません（{} と読めました）",
                    facts.format.label()
                ),
                "秘密鍵のファイルを指してください（`.pub` は公開鍵で、認証には使えません）",
            );
            return Err(EngineError::UnusableKey {
                id: entry.id.clone(),
                format: facts.format.label().to_owned(),
            });
        }

        let secret = passphrase.or(stored);
        if secret.is_none() && facts.needs_passphrase {
            // **どの段階まで進んだかを書く**（実機の要望・Issue #13）。
            // **鍵は読めています。**止まったのはパスフレーズ待ちです。
            self.diag.error(
                Stage::Auth,
                Some(&entry.id),
                format!(
                    "鍵は読めました（{}）。パスフレーズ待ちで止まっています",
                    facts.format.label()
                ),
                "sshboard の画面で人が入れてください（AI はパスフレーズを扱いません・D14）",
            );
            return Err(EngineError::PassphraseNeeded {
                id: entry.id.clone(),
            });
        }
        // **通った分も残す。**失敗だけ残すと、
        // 「どの繋ぎ方を選んだのか」が後から読めません。
        self.diag.info(
            Stage::Auth,
            Some(&entry.id),
            format!("鍵で繋ぎます（{}）", facts.format.label()),
        );
        Ok(Auth::Key {
            path,
            passphrase: secret,
        })
    }
}

/// 「別の側が握っています」を組み立てる。**誰が握っているかを名前で返す。**
/// 記録に出す側の名前。**「人」か「AI」だけ**（PRD §8 — 宛先は入れない）。
/// **閉じた端末の出力に覚えさせた「伏せる字」を忘れる。**閉じたあとまで控えを持ちません。
fn forget_typed(gone: Option<&crate::console::OpenConsole>) {
    if let Some(stream) = gone.and_then(|open| open.stream.as_ref()) {
        stream.forget_masks();
    }
}

fn who(actor: Actor) -> &'static str {
    match actor {
        Actor::Human => "人",
        Actor::Ai => "AI",
    }
}

fn held_by(holder: Actor) -> EngineError {
    EngineError::ConsoleHeldByOther {
        holder: match holder {
            Actor::Human => "人".to_string(),
            Actor::Ai => "AI".to_string(),
        },
    }
}

/// 落とし先に同じ名前があったとき、どうするか。
///
/// **既定は断る側**（`Refuse`）です。上げる側と違い、落とす側が壊すのは
/// **人の手元のファイル**で、sshboard からは元へ戻せません（product-baseline §13）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnConflict {
    /// 既に在ったら断る。**人が「上書きする」と言うまで触らない。**
    #[default]
    Refuse,
    /// 人がその場で上書きを選んだときだけ。
    Overwrite,
}

/// 落とし先を確かめる。**サーバーへ触る前に呼びます。**
fn check_destination(local: &Path, on_conflict: OnConflict) -> Result<(), EngineError> {
    if on_conflict == OnConflict::Refuse && local.exists() {
        return Err(EngineError::Local(format!(
            "{} は既に在ります。上書きしてよいかは人が決めてください",
            local.display()
        )));
    }

    // 落とし先の階層は**勝手に作りません。**作ってしまうと、
    // 打ち間違えたパスがそのまま新しいディレクトリになり、
    // **どこへ落ちたのか分からなくなる**（上げる側の `ensure_dir` は人が明示的に押す）。
    match local.parent() {
        Some(parent) if !parent.as_os_str().is_empty() && !parent.is_dir() => {
            Err(EngineError::Local(format!(
                "{} というディレクトリがありません",
                parent.display()
            )))
        }
        _ => Ok(()),
    }
}

/// `known_hosts` を読む。**読めなくても繋げる**（指紋の固定があるため）。
fn read_known_hosts(explicit: Option<&str>) -> String {
    let path = match explicit {
        Some(path) => PathBuf::from(path),
        None => match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            Some(home) => PathBuf::from(home).join(".ssh").join("known_hosts"),
            None => return String::new(),
        },
    };
    std::fs::read_to_string(path).unwrap_or_default()
}

/// 鍵ファイルを見て、形式とパスフレーズの要否を得る（D28）。
///
/// **中身はここを通り抜けるだけ**で、保持も記録もしません。
/// 読めないときは「判定しない」に倒します。**繋ぎに行って正直に失敗させる**方が、
/// こちらで勝手に断るより理由が分かる。
fn inspect_key_at(path: &str) -> KeyFacts {
    match std::fs::read(path) {
        Ok(bytes) => inspect_key(&bytes),
        Err(_) => KeyFacts {
            format: KeyFormat::Unknown,
            verdict: KeyVerdict::Usable,
            needs_passphrase: false,
        },
    }
}

/// 1 本分の、いま効かせる書き込み範囲。**書けない理由があれば `Err` で返す。**
///
/// 一覧から接続が消えたときは、理由なしで書けない側（人が外した結果なので異常ではない）。
fn current_write_scope(
    id: &str,
    loaded: Result<&Connections, &String>,
) -> Result<WriteScope, String> {
    let connections = loaded.map_err(Clone::clone)?;
    let Some(entry) = connections.get(id) else {
        return Ok(WriteScope::Denied);
    };
    WriteScope::under(&entry.write_roots)
        .map_err(|why| format!("書き込み許可の指定が不正です: {why}"))
}
