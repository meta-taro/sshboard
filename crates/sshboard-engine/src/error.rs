//! 断る理由。**「駄目でした」で終わらせない**（product-baseline §17）。

use std::fmt;

#[derive(Debug)]
pub enum EngineError {
    /// まだどこにも繋がっていない。
    NotConnected,
    /// **開いているのに、宛先が決まっていない**（Issue #8）。
    ///
    /// `NotConnected` と分けます。**同じ「繋がっていません」で括ると、
    /// 人に効かない手順を案内してしまう**からです ——
    /// この状態で「画面で接続を開いてください」と言われても、
    /// **すでに開いています。**何本開いていても、押す所が分からない。
    ///
    /// **勝手に 1 本選んで繋ぎ直しません。**この製品は
    /// 「どのサーバーを触っているか、人に見えていること」を安全の根拠に
    /// しています（PRD §4-1）。**推測した相手へコマンドを流すのが一番危険**です。
    NoTarget { open: usize },
    /// **指した接続が開いていない**（Issue #8）。
    ///
    /// `NotConnected` と分けます。**画面がタブを押したのに開いていない**なら、
    /// 画面が持っている一覧が実態とずれています —— 「接続を開いてください」では
    /// **どのタブが古いのか分かりません。**
    ///
    /// この 2 つ（[`NoTarget`](EngineError::NoTarget) と こちら）を分けたのは、
    /// **報告された文言からどちらの道か判別できなかった**からです。
    /// 同じ「まだサーバーに繋がっていません」を 2 か所が返していました。
    NotOpen { id: String },
    /// 別の接続が開いている。**黙って乗り換えない。**
    AlreadyConnected { id: String, name: String },
    /// 接続一覧に無い識別子。
    UnknownConnection(String),
    /// 接続一覧そのものが読めない。
    Connections(String),
    /// 鍵にパスフレーズが要る。**AI は受け取れない**（D14）。
    PassphraseNeeded { id: String },
    /// 端末を別の側が握っている（D29）。
    ///
    /// **同時に触れるのは 1 人。**人と AI が交互に打つと、
    /// **どちらの意図でもない文字列**がシェルへ入る。
    ConsoleHeldByOther { holder: String },
    /// 端末がまだ開いていない。
    ConsoleNotOpen,
    /// **その接続に端末が何本もあって、どれの話か決められない**（D60）。
    ///
    /// **勝手に 1 本選びません。**推測した端末へ打つのが、いちばん危険です。
    ConsoleAmbiguous { open: usize },
    /// **方針の上限に達した**（`PER_CONNECTION_LIMIT`）。
    ///
    /// 構造ではなく方針です。**画面が描けるようになったら上げます。**
    ConsoleLimitReached { limit: usize },
    /// **AI が端末を握るには、人の許可が要る**（D42）。
    ///
    /// 頼んだことは記録に残り、画面へ出ます。**人が答えるまで握れません。**
    /// これは故障ではなく、**人に気づかせるための一手**です。
    ConsoleApprovalNeeded,
    /// AI は**その接続で既に端末を握っている**（接続ごとに 1 本・D60 改）。
    ///
    /// 同じ接続に AI の端末が 2 本あると、どちらで打っているか人が読み違えます。
    ConsoleOnOtherConnection { id: String },
    /// 指した鍵を認証に使えない（公開鍵・鍵ではないファイル）。
    ///
    /// **形式の名前だけを持ちます。**鍵のパスは接続先の情報なので、
    /// 画面にも記録にも出しません（CLAUDE.md 禁止事項 4）。
    UnusableKey { id: String, format: String },
    /// **人だけが答えられる**（D47）。
    ///
    /// ホスト鍵の承認を AI に渡すと、**初めて見るホストを AI が自分で通せます。**
    /// この製品が「人が見ていること」を安全の根拠にしている以上、そこは渡しません。
    HumanOnly,
    /// **期限付きの許可が長すぎる**（2026-11-16）。
    ///
    /// **縮めずに断ります。**黙って縮めると、人は自分が出した期限を誤って覚えます。
    GrantTooLong { max_hours: u64 },
    /// **その接続についての問いが立っていない。**
    ///
    /// 承認や拒否が、**立っていない問いへ飛んできた**ということです。
    /// 黙って成功にすると、**答えたつもりの人が、答えていない**状態になります。
    NoHostKeyAsk(String),
    /// **ホスト鍵を信用できない。**初見か、登録と食い違う。
    ///
    /// 文字列にせず**構造のまま**返す。画面が「この指紋で登録しますか」を
    /// 出せなければ、人はここで行き止まりになる（**実際になった**）。
    UntrustedHost {
        id: String,
        algorithm: String,
        fingerprint: String,
        /// 登録済みの指紋。**あるのに食い違っているなら、すり替えの疑い。**
        expected: Option<String>,
    },
    /// **許可リストに無いコマンド**（D3）。
    ///
    /// AI が渡せるのは人が書いた一覧の中の識別子だけです。
    /// **これは故障ではありません。**足りていないものが 1 つ見つかった、という報せで、
    /// 断った事実は `readonly-refused.log` に残ります（足す判断は人）。
    NotAllowed { id: String },
    /// **操作が許可リストに無い**（`operations.toml`）。
    ///
    /// `NotAllowed` と分けています。共用していた頃、操作を断った文が
    /// **`readonly.toml` を指していました** —— 置き場は `operations.toml` です。
    /// **AI はその間違ったファイル名を人へ伝えます。**
    ///
    /// 2026-10-23 の実運用で、人は書く場所を探して見つけられず、
    /// **操作が画面の外で行われ、記録も残りませんでした** ——
    /// `run_command` を作らない決定（D3）が守ろうとしたもの
    /// 「人の見ていない所で終わらせない」が、まさに裏返った形です。
    OperationNotAllowed {
        id: String,
        /// 人が書くファイル。**絶対パスで言います**（探させない）。
        path: String,
        /// **1 本も書かれていないのか**（＝まだ書いていないだけ）。
        empty: bool,
    },
    /// 操作が 1 時間あたりの上限に当たった。
    OperationCeiling { id: String, max_per_hour: u32 },
    /// 許可リストそのものが読めない。
    ///
    /// **空として扱いません。**扱うと「許可したのに断られる」になり、
    /// 原因がファイルの書き間違いだと誰も気づけません。
    Allowlist(String),
    /// 点検表（`checks.toml`）が読めない（D72）。**空として扱いません。**
    Checks(String),
    /// 知らない点検。**在るものと、書く所を添えて断ります。**
    UnknownCheck {
        id: String,
        have: Vec<String>,
        path: String,
    },
    /// 用途別ツールに渡す値が足りない・使えない。
    ///
    /// **空のまま投げると、別のものが返ってきます**（`systemctl status` は
    /// 名前が無いと全ユニットを吐く）。サーバーへ行く前に断ります。
    BadArgument(String),
    /// **別の提案が、まだ人の画面で答えを待っている**（2026-10-26）。
    ///
    /// 提案は 1 枠で、2 件目が 1 件目を黙って上書きしていました。
    /// 人の画面から先の提案が消え、AI からは「出した」ように見えます。
    ProposalPending { id: String },
    /// **操作を走らせてよいか、人に尋ねている**（D45 / D48・2026-10-26）。
    ///
    /// 以前は端末の問い（`ConsoleApprovalNeeded`）を返していて、
    /// 「端末を使ってよいか … `console_open` を呼べば握れます」と**操作なのに端末の話**でした。
    /// **どの接続で・パスワードの欄があるか**を返し、AI が人の画面の中身を知れるようにします。
    OperationApprovalNeeded {
        id: String,
        connection: String,
        needs_secret: bool,
    },
    /// **人が画面で操作を断った**（2026-12-02）。尋ねて待っているあいだに答えが出た。
    ///
    /// 断られたあとに問い直すと、人は同じ問いに何度も答えることになります。
    OperationRefused { id: String },
    /// **人が画面で端末を渡さなかった**（2026-12-02）。尋ねて待っているあいだに答えが出た。
    ConsoleRefused,
    /// **出先の 6 桁で許可できなかった**（2026-12-04）。`reason` は人とエージェントが読む理由。
    ///
    /// **画面の問いは消しません。**画面の前の人は、いつでも押せます。
    RemoteApprovalRefused { reason: String },
    /// **その題の項目が、パスワード管理に無い。**
    SavedLoginUnknown { title: String },
    /// **同じ題の項目が何件もある。**勝手に 1 件選びません。
    SavedLoginAmbiguous { title: String, count: usize },
    /// **パスワード管理が閉じている。**開けられるのは、画面の前の人だけです。
    SavedLoginLocked,
    /// **人が画面で「使わない」と答えた。**打っていません。
    SavedLoginDeclined,
    /// **時間内に、人の答えが無かった。**問いは下ろしました（あとから押されて打つことはありません）。
    SavedLoginNoAnswer,
    /// **人の答えが、いま出ている問いのものではなかった**（問いが入れ替わった・もう無い）。
    ///
    /// 何もしていません。画面は、いまの問いを描き直します。
    SavedLoginAskChanged,
    /// **出先の 6 桁（パスワード用）で通せなかった。**打っていません。
    SavedLoginAwayRefused { reason: String },
    /// 保存したパスワードを使えなかった、そのほかの理由。**打っていません。**
    SavedLoginRefused { reason: String },
    /// SSH 側の失敗。ホスト鍵の不一致もここに入る。
    Ssh(sshboard_ssh::SshError),
    /// ローカルのファイルが読めない・書けない。
    Local(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::HumanOnly => write!(
                f,
                "これは人だけが答えられます。sshboard の画面で答えてください"
            ),
            EngineError::GrantTooLong { max_hours } => write!(
                f,
                "期限付きの許可は {max_hours} 時間までです。それより短い期限で出し直してください"
            ),
            EngineError::NoHostKeyAsk(id) => write!(
                f,
                "{id} について、ホスト鍵の問いは立っていません。\
                 答え終わっているか、別の接続の問いです"
            ),
            EngineError::NotConnected => write!(
                f,
                "まだサーバーに繋がっていません。sshboard の画面で接続を開いてください"
            ),
            EngineError::NotOpen { id } => write!(
                f,
                "{id} は開いていません。画面のタブが実態とずれています——\
                 いったん切って繋ぎ直すか、この文言をそのまま貼って報告してください（Issue #8）"
            ),
            EngineError::NoTarget { open } => write!(
                f,
                "{open} 本つながっていますが、操作の宛先が決まっていません。\
                 sshboard の画面でタブを押して、どのサーバーへ送るか選んでください"
            ),
            EngineError::AlreadyConnected { id, name } => write!(
                f,
                "すでに {name}（{id}）へ繋がっています。繋ぎ直すなら、［ファイル］画面の\
                 接続の札にある［切断］を押してから繋いでください（同じ相手へ 2 本は張りません）"
            ),
            EngineError::UnknownConnection(id) => {
                write!(f, "{id} という接続は登録されていません")
            }
            EngineError::Connections(detail) => {
                write!(f, "接続一覧を読めません: {detail}")
            }
            EngineError::PassphraseNeeded { id } => write!(
                f,
                "{id} の鍵にはパスフレーズが要ります。\
                 **sshboard の画面に問いを出しました。**人が入れたら、もう一度繋いでください。\
                 画面が見当たらないときは、人に sshboard を前面へ出して\
                 ［接続］を押してもらってください（AI はパスフレーズを扱いません・D14）"
            ),
            EngineError::ConsoleHeldByOther { holder } => write!(
                f,
                "端末は{holder}が握っています。**同時に触れるのは 1 人です**（D29）。\
                 人は画面の［取り返す］でいつでも取り返せます"
            ),
            EngineError::ConsoleApprovalNeeded => write!(
                f,
                "端末を使ってよいか、いま人に尋ねています。\
                 **人が画面で許可するまで握れません**（D42）。\
                 **呼び直して確かめないでください** —— `await_answer` で待つか、\
                 `pending_status` の `waitingForConsole.granted` を見てください。\
                 真になったら、`console_open` を 1 回呼べば握れます"
            ),
            EngineError::ConsoleAmbiguous { open } => write!(
                f,
                "その接続には端末が {open} 本あります。\
                 **どれの話か、番号で指してください**（list_consoles に出ています。\
                 read_console・console_type は番号を受けます）。\
                 console_open は番号を受けないので、使いたい端末を人に［AI に渡す］で\
                 渡してもらってから呼び直してください（渡された端末を使います）"
            ),
            EngineError::ConsoleLimitReached { limit } => write!(
                f,
                "この接続では、もう端末を開けません（上限 {limit} 本）。\
                 **開いている端末を止めてから開き直してください**"
            ),
            EngineError::ConsoleNotOpen => write!(
                f,
                "端末がまだ開いていません。先に開いてから打ってください"
            ),
            EngineError::ConsoleOnOtherConnection { id } => write!(
                f,
                "AI は {id} で既に端末を握っています。**AI が握れるのは接続ごとに 1 本です**\
                 （どちらで打っているか分からなくなるため）。いま握っている端末を使ってください"
            ),
            EngineError::UnusableKey { id, format } => write!(
                f,
                "{id} に指定されたファイルは認証に使えません（{format} と読めました）。\
                 秘密鍵のファイルを指してください（`.pub` は公開鍵で、認証には使えません）"
            ),
            EngineError::UntrustedHost {
                algorithm,
                fingerprint,
                expected: Some(expected),
                ..
            } => write!(
                f,
                "ホスト鍵が登録と違います（{algorithm} / 見えたもの {fingerprint}・登録 {expected}）"
            ),
            EngineError::UntrustedHost {
                algorithm,
                fingerprint,
                expected: None,
                ..
            } => write!(
                f,
                "初めて見るホストです（{algorithm} / {fingerprint}）。確かめて登録してください"
            ),
            EngineError::NotAllowed { id } => write!(
                f,
                "`{id}` は許可リストにありません。\
                 sshboard が AI に走らせるのは、人が readonly.toml へ書いたものだけです（D3）。\
                 断ったことは記録に残りました。**足すかどうかは人が決めます** —— \
                 **その場で人に頼めます**: propose_operation に実際に打つコマンドを渡すと、\
                 人の画面に全文が出ます（読むだけのコマンドも、操作として登録できます）"
            ),
            EngineError::OperationNotAllowed { id, path, empty } => {
                if *empty {
                    write!(
                        f,
                        "`{id}` は走らせられません。**操作の一覧は、まだ 1 本も書かれていません** ——\
                         無いのではなく、**既定が空**です（D3 / D45）。\
                         置き場は {path} です。**書くのは人**で、AI は id を渡すだけです。\
                         人へ頼むときは propose_operation に**実際に打つコマンドをそのまま**渡してください\
                         （人の画面に全文が出て、人が登録します）"
                    )
                } else {
                    write!(
                        f,
                        "`{id}` は操作の一覧にありません。置き場は {path} です。\
                         打ち間違いでなければ、**人がそこへ足すまで走りません**（D3）。\
                         人へ頼むときは propose_operation に**実際に打つコマンドをそのまま**渡してください\
                         （人の画面に全文が出て、人が登録します）"
                    )
                }
            }
            EngineError::OperationCeiling { id, max_per_hour } => write!(
                f,
                "`{id}` は 1 時間に {max_per_hour} 回までです。\
                 **暴走しても止まる所**なので、回数そのものは人が決めます。\
                 急ぐなら人に走らせてもらってください（人には上限がかかりません）"
            ),
            EngineError::Allowlist(detail) => write!(
                f,
                "コマンドの許可リストを読めません: {detail}。\
                 読めない一覧を空として扱わないので、いまは 1 本も走りません"
            ),
            EngineError::Checks(detail) => write!(
                f,
                "点検表を読めません: {detail}。読めない表を空として扱わないので、いまは 1 本も回しません"
            ),
            EngineError::UnknownCheck { id, have, path } if have.is_empty() => write!(
                f,
                "点検 `{id}` はありません。**点検表には、まだ 1 本も書かれていません。**\
                 書けるのは人だけです（{path}）"
            ),
            EngineError::UnknownCheck { id, have, path } => write!(
                f,
                "点検 `{id}` はありません（在るもの: {}）。足すなら人が {path} へ書きます",
                have.join(" , ")
            ),
            EngineError::BadArgument(detail) => write!(f, "{detail}"),
            EngineError::OperationApprovalNeeded {
                id,
                connection,
                needs_secret,
            } => write!(
                f,
                "人の画面で、操作 {id} を接続 {connection} で走らせてよいか尋ねています（{}）。\
                 **呼び直して確かめないでください** —— `await_answer` で待ち、\
                 `operation` が答えられたら `run_operation` を 1 回だけ呼び直してください。\
                 要らなくなったら `withdraw_proposal` に同じ id を渡して取り下げてください",
                if *needs_secret {
                    "パスワードの欄を出しています。人がその場で入れます"
                } else {
                    "パスワードの欄は出していません。この接続は become = \"ask\" ではありません"
                }
            ),
            EngineError::ProposalPending { id } => write!(
                f,
                "the proposal `{id}` is still waiting for the person's answer on screen. \
                 Only one proposal is shown at a time - wait until they register or dismiss it \
                 (pending_status shows it), then propose the next one. \
                 If you no longer need `{id}`, withdraw it with withdraw_proposal"
            ),
            EngineError::OperationRefused { id } => write!(
                f,
                "人の画面で、操作 {id} は断られました（または問いが取り下げられました）。\
                 **走っていません。**もう一度尋ねないでください —— \
                 人が走らせてよいと言ったときだけ、`run_operation` を呼び直してください"
            ),
            EngineError::ConsoleRefused => write!(
                f,
                "人の画面で、端末は渡されませんでした（または問いが取り下げられました）。\
                 **もう一度尋ねないでください** —— \
                 人が使ってよいと言ったときだけ、`console_open` を呼び直してください"
            ),
            EngineError::RemoteApprovalRefused { reason } => write!(
                f,
                "出先の 6 桁では許可できませんでした: {reason}。\
                 **問いは画面に残っています**（画面の前の人は押せます）"
            ),
            EngineError::SavedLoginUnknown { title } => write!(
                f,
                "「{title}」という題の項目は、パスワード管理にありません。\
                 list_saved_logins で題を確かめてください（題は、人が付けた名前そのままです）"
            ),
            EngineError::SavedLoginAmbiguous { title, count } => write!(
                f,
                "「{title}」という題の項目が {count} 件あります。どれを使うか決められないので、打っていません。\
                 人に、画面の「パスワード」で題を別々のものに変えてもらってください"
            ),
            EngineError::SavedLoginLocked => write!(
                f,
                "パスワード管理が閉じています。**打っていません。**開けられるのは画面の前の人だけです \
                 （確かめの窓の中で開けられます）。人が開けたら、もう一度呼んでください"
            ),
            EngineError::SavedLoginDeclined => write!(
                f,
                "人の画面で、保存したパスワードを使うことは断られました（または問いが取り下げられました）。\
                 **打っていません。**もう一度尋ねないでください —— 人が使ってよいと言ったときだけ、呼び直してください"
            ),
            EngineError::SavedLoginNoAnswer => write!(
                f,
                "時間内に、人の答えがありませんでした。**打っていません。問いは画面から下ろしました** \
                 （あとから押されて、別の場面の端末へ打つことが無いようにです）。\
                 人が画面の前に居ることを確かめてから、もう一度呼んでください（同じ問いを出し直します）"
            ),
            EngineError::SavedLoginAskChanged => write!(
                f,
                "問いが変わりました。押されたのは、いま出ている問いではありません（前の問いは、もう下りています）。\
                 何もしていません。いま出ている問いを読み直してください"
            ),
            EngineError::SavedLoginAwayRefused { reason } => write!(
                f,
                "出先の 6 桁では、保存したパスワードを使えませんでした: {reason}。**打っていません**"
            ),
            EngineError::SavedLoginRefused { reason } => {
                write!(f, "保存したパスワードを使えません: {reason}")
            }
            EngineError::Ssh(error) => write!(f, "{error}"),
            EngineError::Local(detail) => write!(f, "手元のファイルを扱えません: {detail}"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<sshboard_ssh::SshError> for EngineError {
    fn from(error: sshboard_ssh::SshError) -> Self {
        EngineError::Ssh(error)
    }
}
