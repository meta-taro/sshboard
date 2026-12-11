//! サーバーに触る MCP ツール。**すべて Engine を通ります**（PRD §4-1）。
//!
//! ここに `run_command(cmd)` 相当を **1 つも置きません**（D3）。
//! 引数で任意の文字列をシェルへ渡す口を作った時点で、危険は「使わない約束」でしか
//! 防げなくなります。
//!
//! 書き込みは接続ごとの囲いの中だけです（D22）。囲いは人が画面で設定します。
//! **AI がパスフレーズを受け取る項目はここにありません**（D14）。

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router, ErrorData};
use serde::Deserialize;
use sshboard_band::Actor;
use sshboard_connections::sudo_note;
use sshboard_engine::EngineError;
use tokio_util::sync::CancellationToken;

use crate::about::{changes_since, CHANGELOG};
use crate::server::SshboardMcp;

/// 一度に読み書きする上限。**丸ごとメモリに載るため。**
/// 実測でここに当たったら、分割送信を入れて上げる（YAGNI）。
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// 記録を何件返すか。**多すぎると AI の文脈を食う。**
const DEFAULT_DIAGNOSTICS: usize = 40;
const MAX_DIAGNOSTICS: usize = 200;

/// **頼む口が、人の答えをその場で待つ長さ**（2026-12-02）。
///
/// **50 秒**（2026-12-07 に 5 分から縮めた）。席の側の呼びの上限（60 秒の所が多い）より
/// 先に「まだ待っています」を返さないと、席が先に時間切れになり、問いだけが残りました
/// （別の席からの報告）。続きは `await_answer` で待てます（問いは画面に残ります）。
const ASK_WAIT: std::time::Duration = std::time::Duration::from_secs(50);

/// 断り方を MCP の形へ。**接続先を混ぜない**（PRD §8）。
/// **クライアントが取り消したら、待つのをやめる**（Issue #31 の③）。
///
/// MCP には `notifications/cancelled` が在り、rmcp はそれを受けて
/// **その呼び出しの札（`CancellationToken`）を倒します。**
/// ところが待っている側がその札を見ていなければ、**倒されても待ち続けます** ——
/// 「止める手段が無い」と報告された形がこれです。
///
/// **走らせたものを殺すのではなく、待つのをやめます。**
/// 待つ future を落とすと russh のチャネルが閉じ、相手側の実行は多くの場合
/// `SIGHUP` で終わります。**終わらないこともあります**（`nohup` で走っているもの）——
/// そこは返り文で正直に言います。
pub(crate) async fn until_cancelled<T>(
    ct: &CancellationToken,
    work: impl std::future::Future<Output = Result<T, ErrorData>>,
) -> Result<T, ErrorData> {
    tokio::select! {
        done = work => done,
        () = ct.cancelled() => Err(ErrorData::internal_error(
            "cancelled: sshboard stopped waiting for this. \
             The remote command may still be running - check with process_list \
             or read_stream before running it again.".to_string(),
            None,
        )),
    }
}

pub(crate) fn refuse(error: EngineError) -> ErrorData {
    match error {
        // 設定漏れ・人にしかできないことは、AI が次に何をすべきか分かる形で返す。
        EngineError::NotConnected
        | EngineError::AlreadyConnected { .. }
        | EngineError::UnknownConnection(_)
        | EngineError::PassphraseNeeded { .. }
        // **許可リストに足せるのは人だけ**（D3）。AI へは「人に頼め」と返す。
        | EngineError::NotAllowed { .. }
        // **操作の断りも「人が決めること」の側。**AI の失敗ではありません。
        | EngineError::OperationNotAllowed { .. }
        | EngineError::OperationCeiling { .. }
        | EngineError::Allowlist(_)
        // **点検表を書けるのも人だけ**（D72）。
        | EngineError::Checks(_)
        | EngineError::UnknownCheck { .. }
        // 値が足りないだけ。**AI が直せる。**
        | EngineError::BadArgument(_)
        // **人が前の提案に答えるのを待つ。**AI が待てば通る。
        | EngineError::ProposalPending { .. }
        // **指紋を確かめて登録できるのは人だけ。**AI へは「人に頼め」と返す。
        | EngineError::UntrustedHost { .. }
        // **出先の 6 桁が通らなかった。**理由は人の側（登録・remote = true・数字）にある。
        | EngineError::RemoteApprovalRefused { .. }
        // **保存したパスワードを使えなかった。**決めるのは人（題・解錠・許可・6 桁）。
        | EngineError::SavedLoginUnknown { .. }
        | EngineError::SavedLoginAmbiguous { .. }
        | EngineError::SavedLoginLocked
        | EngineError::SavedLoginDeclined
        | EngineError::SavedLoginNoAnswer
        | EngineError::SavedLoginAskChanged
        | EngineError::SavedLoginAwayRefused { .. }
        | EngineError::SavedLoginRefused { .. } => {
            ErrorData::invalid_params(error.to_string(), None)
        }
        other => ErrorData::internal_error(other.to_string(), None),
    }
}

#[tool_router(router = ssh_tool_router, vis = "pub")]
impl SshboardMcp {
    /// 登録済みの接続を開く。**画面に出ます。**
    #[tool(
        description = "Open the SSH connection registered under this id. sshboard can hold several connections open at once - opening one does not close the others, and every one of them appears on screen for the human. Every tool that touches a server takes connection_id - name the connection on each call; nothing follows the tab the person has on screen. Use session_status to see every connection currently held open. Takes no password or passphrase - if the key needs one, this call refuses and **puts the question on the human's screen**; ask them to answer it, then call connect again. Do not call it in a loop - one question is already showing. Call diagnostics to see how far the attempt got."
    )]
    pub async fn connect(
        &self,
        Parameters(request): Parameters<ConnectionId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        // **パスフレーズは常に None。**AI の経路から秘密を渡す余地を作らない（D14）。
        let engine = self.engine()?;
        let opened = until_cancelled(&ct, async {
            engine
                .connect(Actor::Ai, &request.connection_id, None)
                .await
                .map_err(refuse)
        })
        .await?;
        render(&opened)
    }

    /// 開いている接続を閉じる。**省略するといまの宛先。**
    #[tool(
        description = "Close one open SSH connection. Call this only when the person asks you to disconnect. When your work is done, leave it open: the person may have typed a password, switched user or approved something to open it, and closing it makes them do all of that again. Omit connection_id to close the one operations currently go to."
    )]
    pub async fn disconnect(
        &self,
        Parameters(request): Parameters<MaybeConnectionId>,
    ) -> Result<String, ErrorData> {
        match self
            .engine()?
            .disconnect(Actor::Ai, request.connection_id.as_deref())
            .await
        {
            Some(open) => Ok(format!("closed `{}`", open.id)),
            None => Ok("nothing was open".to_string()),
        }
    }

    /// 操作の宛先を変える。**開いているものの中からしか選べません。**
    #[tool(
        description = "Move the person's focused tab to one of the already-open connections. sshboard can hold several at once. This changes what their own screen operations go to - it does not steer your tools, which go wherever their connection_id says."
    )]
    pub async fn focus_connection(
        &self,
        Parameters(request): Parameters<ConnectionId>,
    ) -> Result<String, ErrorData> {
        let opened = self
            .engine()?
            .focus(&request.connection_id)
            .await
            .map_err(refuse)?;
        render(&opened)
    }

    /// 人の画面を「こちらを見て」と動かす（D44）。**サーバーへは触りません。**
    #[tool(
        description = "Ask the person at the screen to look at one of sshboard's tabs: \
                       connections, files, console, band or diag. **This only asks.** \
                       It grants you nothing and runs nothing, and the screen refuses to move \
                       while they are answering a question, typing in a field, or have just \
                       switched tabs themselves - that is them working, not a fault. \
                       Use it after opening the console so they can watch what you type, \
                       instead of writing 'please open the terminal tab' in chat. \
                       For `files` you may also pass connection_id, path (a folder on that \
                       server) and select (one file name inside it): the folder is checked \
                       first, then the tab opens there with that file selected - nothing is \
                       opened, moved or deleted. The reply names what happened: done, \
                       not_found (no such folder), denied (no permission to read it), \
                       file_not_found (the folder exists, the file does not), busy (the person \
                       is typing or answering - try later) or no_screen (no window is open)."
    )]
    pub async fn show_view(
        &self,
        Parameters(request): Parameters<ShowViewRequest>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let wanted = request.view.trim().to_lowercase();
        if !crate::view::VIEWS.contains(&wanted.as_str()) {
            return Err(ErrorData::invalid_params(
                format!(
                    "{wanted} という画面はありません。使えるのは {} です",
                    crate::view::VIEWS.join(" / ")
                ),
                None,
            ));
        }

        if let Some(open) = crate::open_files::OpenFiles::from_request(&wanted, &request)? {
            return self.open_files(open, ct).await;
        }

        let Some(viewer) = self.viewer() else {
            return Err(ErrorData::internal_error(
                "画面がありません（ヘッドレスで動いています）".to_string(),
                None,
            ));
        };

        // **帯に載せる**（D44）。載らないと、人は自分が触っていないのに
        // **画面が動いた理由を知れません。**
        self.show(&format!("show_view {wanted}")).await?;

        viewer
            .show(&wanted)
            .await
            .map_err(|why| ErrorData::internal_error(why, None))?;
        Ok(format!(
            "asked the person to look at `{wanted}`. \
             They may be busy - the screen does not move while they are working."
        ))
    }

    /// 人が許した操作を走らせる（D45）。**渡せるのは id だけ。**
    #[tool(
        description = "Ask the human to add an operation to their allowlist. **This does not run anything and does not write any file.** sshboard ships an empty operations list on purpose: the AI may only pass an id, and what runs is the literal string the human wrote. When run_operation refuses because nothing is registered, call this with the exact command you would need, a short id, why it is needed, and an hourly ceiling. The proposal appears on the human's screen with the command shown verbatim; **the human - not you - writes the file**, and registering it still does not let it run (the usual approval question comes first). Refused before the human ever sees it if the command touches something that can never be allowed (sudoers, authorized_keys, ssh keys, /etc/shadow, user and group changes, mkfs, dd, rm -rf) or if max_per_hour is 0. Do not propose the same thing twice - the question is already showing."
    )]
    pub async fn propose_operation(
        &self,
        Parameters(request): Parameters<ProposeOperation>,
    ) -> Result<String, ErrorData> {
        self.engine()?
            .propose_operation(
                Actor::Ai,
                sshboard_engine::OperationProposal {
                    id: request.operation_id.clone(),
                    run: request.run,
                    description: request.description,
                    max_per_hour: request.max_per_hour,
                },
            )
            .await
            .map_err(refuse)?;
        let engine = self.engine()?;
        let away = crate::away::away_note(
            engine.proposal_for_remote().await,
            engine.remote_key_registered().await,
        );
        Ok(format!(
            "`{}` を人の画面へ出しました。**まだ何も走っていません。**\n\
             書くのは人で、登録されても実行には別の承認が要ります。\n\
             人が押すまで、これ以上呼ばないでください（問いは出たままです）。\n\
             押されたかは `pending_status` の `waitingForProposal` で分かります —— \
             **`null` になったら、人が登録したか断ったかです**（`list_operations` で確かめられます）。{away}",
            request.operation_id
        ))
    }

    /// **AI が自分の提案・承認の問いを取り下げる**（2026-11-27・11-30 に承認の問いも）。人に問う範囲を減らすだけ。
    #[tool(
        description = "Withdraw your own question that is still waiting on the human's screen: an operation proposal from propose_operation, or a \"may I run this?\" approval that run_operation raised. Proposals are shown one at a time, so a stale one blocks propose_operation until it is gone - and the person may be away and unable to answer either kind. Pass the exact operation_id you proposed or asked to run; only questions you raised can be withdrawn (a question the person raised by pressing run themselves is theirs). Any other id is refused, so you cannot clear a different question by mistake. Withdrawing an approval request does not approve it - calling run_operation again asks again. any other id is refused, so you cannot clear a different proposal by mistake. **Nothing is written and nothing runs**; the question simply disappears from their screen and a line appears in the band saying you withdrew it. Then you may propose the next one."
    )]
    pub async fn withdraw_proposal(
        &self,
        Parameters(request): Parameters<WithdrawProposal>,
    ) -> Result<String, ErrorData> {
        self.engine()?
            .withdraw_proposal(Actor::Ai, &request.operation_id)
            .await
            .map_err(refuse)?;
        Ok(format!(
            "`{}` を取り下げました。人の画面から問いが消え、帯に 1 行残りました。\n\
             **何も書いていませんし、何も走っていません。**次の提案を出せます。",
            request.operation_id
        ))
    }

    #[tool(
        description = "Run one of the state-changing operations the human listed in \
                       operations.toml, by id. **You cannot pass a command** - only an id, \
                       and only ids that are already in that file. If it needs approval, \
                       it puts the exact command on the human's screen and **waits right \
                       there (up to 50 seconds) until they press a button** - when they allow \
                       it, this same call goes on and returns the result, so do not call it \
                       again; when they refuse, it says so, and you must not ask again unless \
                       they tell you to. Only if nobody answers in time does it return \
                       \"approval needed\" with the question still on screen - then wait with \
                       await_answer rather than stopping. **One approval runs it once** - unless the person chose \
                       \"allow until I take it away\" for that operation on that connection, \
                       in which case it runs without asking until they take it away (also for \
                       sudo operations: the password typed once is remembered in memory for that \
                       connection until the app quits or Stop AI). If the command contains \
                       `{file}` (list_operations shows `takesFile`), pass `file`: a path under \
                       this connection's write roots - typically a batch or cron file you \
                       uploaded. It is single-quoted into the command; anything outside the \
                       write roots, or a symbolic link, is refused. This is how you try out a batch you placed and \
                       install it into cron without the person writing a new operation for each \
                       one. There is also an hourly \
                       ceiling per operation. Use list_operations to see what exists. \
                       This is also how you reach anything only root can read: if the \
                       human set `become = \"ask\"` on the connection, an operation whose \
                       command starts with `sudo` gets a password box on their screen, \
                       and sshboard feeds what they type to sudo over stdin. \
                       **You never see it and it is never written to disk.** If reading a \
                       file fails with a permission error, say which path you could not \
                       read and suggest they add an operation for it - do not ask them to \
                       paste the contents to you."
    )]
    pub async fn run_operation(
        &self,
        Parameters(request): Parameters<OperationId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        // **取り消されたら待つのをやめます**（Issue #31 の③）。
        // ここは**正しく何十分もかかることがある**ので、一律の締め切りではなく
        // 「人が止めたら止まる」でなければいけません。
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    // **尋ねたら、人が押すまでその場で待つ**（2026-12-02）。押されたらそのまま走る。
                    .run_operation_asking(
                        Actor::Ai,
                        &request.operation_id,
                        request.file.as_deref(),
                        ASK_WAIT,
                    )
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;

        // **「sudo が無い」を「パスワードが違う」に見せない**（2026-09-25）。
        //
        // 実運用で 3 時間溶けました。`su -` で運用しているサーバーには
        // `operations.toml` が原理的に届かないのに、返ってくる字は
        // 「パスワードが与えられませんでした」です。**AI が入れ直しを促し、
        // 人が何度も打ち直す**という形になりました。
        //
        // **stderr は 1 バイトも変えません**（サーバーが言ったことは、そのまま渡す）。
        // 読み方の手掛かりを、別の欄として添えます。
        //
        // **become が書かれていないのに sudo がパスワードを求めた**ときも同じく添えます
        // （Windows 実機・2026-10-26 —— 人の画面に欄が出ないまま落ちていた）。
        let note = if ran.succeeded() {
            None
        } else {
            let run = engine
                .operations()
                .ok()
                .and_then(|listed| listed.get(&request.operation_id).map(|op| op.run.clone()))
                .unwrap_or_default();
            sudo_note(
                &run,
                engine.on(&request.connection_id, engine.elevation()).await,
                &ran.err,
            )
        };
        let (out, out_cut) = capped(ran.out);
        let (err, err_cut) = capped(ran.err);
        serde_json::to_string(&serde_json::json!({
            "operationId": request.operation_id,
            "stdout": out,
            "stderr": err,
            // **返してこないサーバーもある。**分からないことを 0 と言わない。
            "exitCode": ran.status,
            "outputWasTruncated": out_cut || err_cut,
            "note": note,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// 人が列挙した操作の一覧（D45）。**サーバーへは触りません。**
    #[tool(
        description = "List the state-changing operations the human has listed in \
                       operations.toml: their ids, what each one actually runs, the \
                       description the human wrote, and the hourly ceiling. **Empty until \
                       a person writes that file** - sshboard ships with none. \
                       `takesFile: true` means the command contains `{file}`: pass a path \
                       under this connection's write roots as `file` to run_operation."
    )]
    pub async fn list_operations(&self) -> Result<String, ErrorData> {
        self.show("list_operations").await?;

        let listed = self.engine()?.operations().map_err(refuse)?;
        let shown: Vec<_> = listed
            .all()
            .iter()
            .map(|held| {
                serde_json::json!({
                    "id": held.id,
                    "runs": held.run,
                    "description": held.description,
                    "maxPerHour": held.max_per_hour,
                    // `{file}` が在る操作は、run_operation に file を 1 つ渡します。
                    "takesFile": held.takes_file(),
                })
            })
            .collect();
        serde_json::to_string(&shown)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// **この道具が何なのかを名乗る。**サーバーへは触りません。
    ///
    /// 実機からの要望（2026-09-09）——
    ///
    /// > MCP にこのソフト概要みたいなのを AI エージェント向けに出力するやつ設置したい。
    /// > **バージョンごとになにが変わったかも返す**ように。
    ///
    /// **走っている実行ファイルに焼き込んであります**（`include_str!`）。
    /// 手元のファイルを読みに行くと、**配った版と中身がずれます。**
    #[tool(
        description = "What sshboard is, what you as an AI may and may not do through it,                        and what changed in each version. Read this first when you are new                        to this server, and pass `since` with the version you last saw to                        get only what changed. Touches no remote server and puts nothing                        on the human's screen."
    )]
    pub async fn about_sshboard(
        &self,
        Parameters(request): Parameters<AboutRequest>,
    ) -> Result<String, ErrorData> {
        // **帯へ出しません。**名乗るだけでサーバーへは触らず、
        // 人に見せる価値のある動きではありません（`pending_status` と同じ扱い）。
        let running = env!("CARGO_PKG_VERSION");
        let Some(changes) = changes_since(CHANGELOG, request.since.as_deref()) else {
            return Err(ErrorData::invalid_params(
                format!(
                    "sshboard has no version `{}`. This server is running {running}.                      Omit `since` to get the whole history.",
                    request.since.unwrap_or_default()
                ),
                None,
            ));
        };
        let history: Vec<_> = changes
            .iter()
            .map(|one| {
                serde_json::json!({
                    "version": one.version,
                    "headline": one.headline,
                    "changes": one.body,
                })
            })
            .collect();

        serde_json::to_string(&serde_json::json!({
            "version": running,
            "whatThisIs": WHAT_THIS_IS,
            "howItWorks": HOW_IT_WORKS,
            "whatYouCanDo": WHAT_YOU_CAN_DO,
            "whatYouCannotDo": WHAT_YOU_CANNOT_DO,
            "history": history,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// **人が答えたかどうか**を知る口（Issue #20）。**サーバーへは触りません。**
    #[tool(
        description = "Check whether the person has answered anything you asked for: the \
                       console hold, a key passphrase, a host key to confirm, or an operation \
                       approval. **Touches no remote server and shows nothing on their \
                       screen**, so polling this is free - use it instead of re-calling \
                       console_open or connect in a loop. A field being null means that \
                       question is no longer waiting; it does NOT mean the connection \
                       succeeded - ask session_status for that. When a connect stops, the \
                       thing that is now blocking moves between waitingForPassphrase and \
                       waitingForHostKey, so read whichever is non-null rather than assuming \
                       the first one you saw still holds. For the console, \
                       `waitingForConsole.granted` being true means **the person has already \
                       said yes and you have not opened it yet** - call console_open once \
                       instead of waiting, and do not ask them again. \
                       `console.holder` is \"allowedToYou\" in that state; \"human\" means they \
                       are actually using it."
    )]
    pub async fn pending_status(&self) -> Result<String, ErrorData> {
        // **帯へ載せません。**何度呼んでも人の画面に何も出ない、が要点です。
        // 載せると、ポーリングのたびに帯が埋まります。
        let engine = self.engine()?;
        // **あなたが握っている 1 本について答えます**（D60）。
        // 端末は接続ごとに持てるようになったので、「握っているか」だけでは
        // **どこを握っているのか**が言えません。
        let mine = engine
            .console_list()
            .await
            .into_iter()
            .find(|held| held.holder == Actor::Ai)
            .map(|held| held.connection);
        // **許可は出たが、まだ開いていない**（別セッションの報告・2026-09-29）。
        //
        // これが無かったので、AI は 2 つの状態を区別できませんでした ——
        // 「人がいま打っている（待つべき）」と
        // 「許可は出た（呼べば取れる）」が、どちらも `holder: "human"` に見えた。
        // **人が何度許可を押しても、AI は気づけませんでした。**
        let may_open = engine.console_may_open(Actor::Ai).await;
        let asked_on = engine.console_request_on().await;
        let holder = match (&mine, &may_open) {
            (Some(_), _) => "ai",
            // **握りはこちらに在るが、端末はまだ立っていない。**
            // 「人が使っている」と言ってはいけません。
            (None, Some(_)) => "allowedToYou",
            (None, None) => match engine.console_connection().await {
                Some(_) => "human",
                None => "none",
            },
        };
        serde_json::to_string(&serde_json::json!({
            "console": {
                "holder": holder,
                // **あなたが握っている接続。**握っていなければ、人の画面が向いている接続。
                "onConnection": mine.clone().or(engine.console_connection().await),
                "youHold": mine,
                // **人の答え待ちか。**true の間は、頼み直さないこと。
                "waitingForTheHuman": asked_on.is_some(),
                // **どの接続について答え待ちか**（D60）。
                "waitingOnConnection": asked_on.clone(),
                // **許可は出ている。console_open を呼べば握れます。**
                // null なら、呼んでも許可を尋ね直されます。
                "youMayOpen": may_open.clone(),
            },
            // **端末の許可の待ち**（別セッションの報告・2026-09-29）。
            //
            // 他の `waitingForXxx` と**並びを揃えます。**揃っていなかったので、
            // 使う側は `console` の中を覗かないと分からず、
            // **「もう押したのに気づかない」が起きました。**
            //
            // `granted` が真なら、**待つのをやめて `console_open` を呼ぶ**。
            "waitingForConsole": (asked_on.is_some() || may_open.is_some()).then(|| {
                serde_json::json!({
                    "onConnection": asked_on.clone().or_else(|| may_open.clone()),
                    // 人がまだ答えていない。**押し直させない。**
                    "granted": asked_on.is_none() && may_open.is_some(),
                })
            }),
            // **出したままの提案**（実機の報告・2026-10-23）。
            //
            // `propose_operation` は「人が押すまで、これ以上呼ばないでください」と
            // 返しておきながら、**押されたかを確かめる口がありませんでした。**
            // 待てと言って、待ち終わりを知らせないのは筋が通りません。
            //
            // `null` になったら、**人が登録したか、断ったか**です
            // （どちらかは `list_operations` で分かります）。
            "waitingForProposal": match engine.operation_proposal() {
                None => serde_json::Value::Null,
                Some(asked) => {
                    // **出先で人が読む全文と指紋**（2026-12-06）。
                    // 人の認証アプリに**登録用の項目**が無ければ null（出先からは登録できない）。
                    let away = engine.proposal_for_remote().await;
                    serde_json::json!({
                        "operationId": asked.id,
                        // **中身も返します。**人の画面に出ているものと同じで、
                        // 秘密は入りません（人が書いた文字列ですらなく、AI が出した案）。
                        "run": asked.run,
                        "registersAs": away.as_ref().map(|(contents, _)| contents),
                        "fingerprint": away.as_ref().map(|(_, fingerprint)| fingerprint),
                        // **出先から登録できるか。**できるなら、要るのは登録用の 6 桁
                        // （実行用とは別の項目）。できないなら、人が画面で登録します。
                        "awayRegistration": if away.is_some() {
                            serde_json::json!({
                                "possible": true,
                                "codeFromEntry": crate::away::REGISTER_ENTRY,
                                "purpose": "register",
                            })
                        } else {
                            serde_json::json!({
                                "possible": false,
                                "why": "the person has no register entry in their authenticator app; \
                                        they register this at the screen. A run code cannot register.",
                            })
                        },
                    })
                }
            },
            // 鍵のパスフレーズ待ちの接続（識別子だけ）。
            "waitingForPassphrase": engine.passphrase_request(),
            // **ホスト鍵の確認待ち**（Issue #24）。
            //
            // これが無かったので、ホスト鍵で止まっているのに
            // **「パスフレーズ待ち」と言い続けていました。**
            // 人が見ているのは「この指紋で登録しますか」の画面なので、
            // **指紋も添えます** —— 識別子だけでは、人は答えられません。
            "waitingForHostKey": engine.host_key_request().map(|asked| {
                serde_json::json!({
                    "id": asked.id,
                    "algorithm": asked.algorithm,
                    "fingerprint": asked.fingerprint,
                    // 登録済みと食い違っているなら、**すり替えの疑い**。
                    "expected": asked.expected,
                })
            }),
            // **保存したパスワードを使ってよいかの問い**。待っている `use_saved_login` が
            // 戻ると消えます。題と打つ先だけで、中身は入りません。
            "waitingForSavedLogin": engine.login_use_request().map(|asked| {
                serde_json::json!({
                    "askId": asked.ask_id,
                    "title": asked.title,
                    "target": asked.target,
                    "connection": asked.connection,
                    "console": asked.console,
                    "operation": asked.operation,
                })
            }),
            // 走らせてよいかを尋ねている操作（識別子と、実際に打つもの）。
            // `needsSecret` は **人がその場でパスワードを入れる必要があるか**（D48）。
            // **秘密そのものは、ここにも他のどこにも流れません。**
            // **最後に人が答えた操作の問い**（2026-12-07）。`waitingForOperation` が null に
            // なったとき、許可（approved）か拒否か、許可済みでまだ走っていない（waitingToRun）かを読む。
            "lastOperationAnswer": engine.last_operation_answer().await,
            "waitingForOperation": engine.operation_request().map(|asked| {
                serde_json::json!({
                    "id": asked.id,
                    "runs": asked.runs,
                    "needsSecret": asked.needs_secret,
                    // **どの接続で走るか。**人がタブを移すと宛先が変わり、許可は付いてこない。
                    "connection": asked.connection,
                })
            }),
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// **人が答えるまで待つ**（2026-09-24）。
    #[tool(
        description = "Wait until the person at the screen answers something you asked for, \
                       instead of polling pending_status in a loop. Blocks for up to \
                       timeout_secs (default 50, max 300) and returns as soon as any pending \
                       question is answered - the console hold, a key passphrase, a host key, \
                       or an operation approval. A question that appears after you call (for \
                       example the host key of a connect you just started) is waited for too. \
                       \
                       Three outcomes, and they mean different things. **nothingPending**: no \
                       question appeared before the timeout, so there was nothing to wait for. \
                       **answered**: the person \
                       acted; `answered` names what they answered and `waiting` what is still \
                       open. For an operation, pending_status's `lastOperationAnswer` says \
                       whether it was approved or refused and whether it is approved but has \
                       not run yet (`waitingToRun` - call run_operation once more). \
                       **stillWaiting**: the timeout ran out and they have not answered yet, \
                       which is not the same as being refused - you may wait again. \
                       \
                       Touches no remote server and shows nothing on their screen."
    )]
    pub async fn await_answer(
        &self,
        Parameters(request): Parameters<AwaitAnswer>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        // **帯へ載せません**（`pending_status` と同じ扱い）。
        // **待っているだけで人の画面に何も出ない**、が要点です。
        let engine = self.engine()?;
        let secs = request.timeout_secs.unwrap_or(50).clamp(1, 300);
        // **待つのが仕事の道具なので、取り消しがいちばん効きます。**
        // 呼んだ側が止めたのに、こちらが 300 秒抱え込むのは筋が通りません。
        let answered = until_cancelled(&ct, async {
            Ok(engine
                .wait_for_answer(std::time::Duration::from_secs(u64::from(secs)))
                .await)
        })
        .await?;
        serde_json::to_string(&answered)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// **出先の許可**（2026-12-04）。人が RC で打ち返したスマホの 6 桁を渡す。
    ///
    /// **6 桁は用途ごとに別**です（走らせる許可・新しい操作の登録）。
    /// 片方の数字は、もう片方を通しません。
    #[tool(
        description = "Pass on a 6-digit code the person read from the authenticator app on \
                       their phone - for when they are away from the screen and talking to \
                       you remotely (for example Claude Code remote control). **You cannot \
                       make this code yourself and must not try.** \
                       \
                       **There are two codes here, and they are different entries in the \
                       person's app.** The entry named `sshboard` gives the code that \
                       approves a RUN of the operation that is waiting. The entry named \
                       `sshboard-register` gives the code that REGISTERS your waiting \
                       propose_operation draft. A run code cannot register anything and a \
                       register code cannot approve a run. (A third entry, \
                       `sshboard-password`, exists only for use_saved_login: its code goes \
                       in that tool's `away_code`, never here, and neither of these two \
                       codes types a password.) Ask the person for the code of the purpose you need, \
                       name the entry, and say exactly what it will do (pending_status shows \
                       what is waiting). **Never describe one as the other** - do not ask for \
                       \"the code to run X\" when you mean to register, or the reverse. The \
                       person chooses which entry to read from what you tell them; a wrong \
                       description gets you a code that is refused and counts against the \
                       five wrong tries. Pass exactly what they typed. \
                       \
                       **Approving a run** (`purpose` omitted or \"run\"): only operations the \
                       person marked `remote = true` in operations.toml can be approved this \
                       way, and never one that needs a password. If nothing is waiting, \
                       nothing is approved. On success it returns the approved operation id. \
                       A run_operation call that is still waiting goes ahead by itself; if \
                       yours already returned \"approval needed\", call run_operation once \
                       more. \
                       \
                       **Registering a proposal from away** (`purpose`: \"register\"): your \
                       propose_operation result (and pending_status's waitingForProposal) \
                       carries `registersAs` - the exact text that will be added to \
                       operations.toml. Tell the person to open that tool result and read \
                       the text themselves; do not retell it in your own words. They answer \
                       with the 6 digits from their `sshboard-register` entry. If they never \
                       set that entry up, registering from away is refused: the person \
                       registers at the screen when they are back, and you must not ask for \
                       a run code instead. Registering does not run anything: the new \
                       operation gets `remote = true`, and running it needs a run code as \
                       usual. `registersAs` also comes with a 4-letter `fingerprint`; you may \
                       pass it in `fingerprint` and a mismatch is refused (the draft changed \
                       after it was read), but it is visible to you, so it is not what \
                       protects registration - the separate code is. \
                       \
                       Each code works once, and each purpose counts wrong codes separately: \
                       five wrong in a row stop that purpose until the person sets it up \
                       again at the screen. If a code is refused, what was waiting stays on \
                       the screen - read the reason, and do not guess codes. Both kinds of \
                       approval are written to the activity band, where the person reads \
                       them when they are back."
    )]
    pub async fn approve_with_code(
        &self,
        Parameters(request): Parameters<CodeFromPerson>,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        // **時刻はこの機械の時計。**AI に時刻を渡させない（ずらして古い数字を通させない）。
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?
            .as_secs();
        let fingerprint = request.fingerprint.as_deref();
        let purpose = crate::away::purpose_of(request.purpose.as_deref(), fingerprint.is_some())
            .map_err(|why| ErrorData::invalid_params(why, None))?;
        // **登録は、登録用の 6 桁だけが通します**（実行用の数字では登録できません）。走らせはしません。
        if purpose == crate::away::CodePurpose::Register {
            let registered = engine
                .register_with_code(&request.code, fingerprint, now)
                .await
                .map_err(refuse)?;
            return serde_json::to_string(&serde_json::json!({
                "registered": registered,
                "remote": true,
                "ran": false,
            }))
            .map_err(|error| ErrorData::internal_error(error.to_string(), None));
        }
        let approved = engine
            .approve_with_code(&request.code, now)
            .await
            .map_err(refuse)?;
        serde_json::to_string(&serde_json::json!({ "approved": approved }))
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// いま何が開いているか。**サーバーへは触りません。**
    #[tool(
        description = "List every connection sshboard currently holds open, where the AI may write on each, and which one the person's screen is focused on (operationsGoTo). Your tools do not follow that focus - they take connection_id. `closed` lists connections that are no longer open, with when sshboard noticed (noticedAt, UNIX seconds) and who closed them: human, ai, or network (the server or the network dropped it - connect again). Touches no remote server."
    )]
    pub async fn session_status(&self) -> Result<String, ErrorData> {
        self.show("session_status").await?;

        let engine = self.engine()?;
        let open = engine.open_connections().await;
        let active = engine.active().await;
        // **いつ・なぜ切れたか**（2026-12-07）。網が切ったものは `by: "network"`。
        let closed = engine.closed_connections().await;

        serde_json::to_string(&serde_json::json!({
            // **開いているものは 1 本残らずここに出ます**（D25）。
            "open": open,
            "closed": closed,
            // **人の画面の**操作がどれへ行くか。AI の道具はこれに従わない（connection_id で名指し）。
            "operationsGoTo": active.map(|open| open.id),
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// 何が起きたかの記録。**サーバーへは触りません。**
    ///
    /// **詰まったときに、AI が自分で状況を掴むための口です。**
    /// 「繋がりません」だけ返して終わりにすると、AI は次の一手を選べません。
    #[tool(
        description = "Read sshboard's recent diagnostic log: which stage each attempt reached, why it stopped, and what to do next. Call this first when something failed. Contains no hostnames, usernames, or secrets. Touches no remote server."
    )]
    pub async fn diagnostics(
        &self,
        Parameters(request): Parameters<HowMany>,
    ) -> Result<String, ErrorData> {
        self.show("diagnostics").await?;

        let diag = self.engine()?.diagnostics();
        let limit = request
            .limit
            .unwrap_or(DEFAULT_DIAGNOSTICS)
            .min(MAX_DIAGNOSTICS);

        serde_json::to_string(&serde_json::json!({
            "events": diag.recent(limit),
            "kept": diag.len(),
            // **黙って消さない。**「全部見えている」と誤解させない。
            "droppedBecauseOlderThanTheBuffer": diag.dropped(),
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// ディレクトリの一覧。
    #[tool(description = "List one directory on the connected server.")]
    pub async fn list_directory(
        &self,
        Parameters(request): Parameters<RemotePath>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let entries = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .list_dir(Actor::Ai, &request.path)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;

        let listed: Vec<_> = entries
            .into_iter()
            .map(|entry| {
                serde_json::json!({
                    "name": entry.name,
                    "isDir": entry.is_dir,
                    "size": entry.size,
                })
            })
            .collect();
        serde_json::to_string(&listed)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// 1 件の属性。
    #[tool(
        description = "Look at one file or directory on the connected server: size, permissions \
                       (octal), last modified time and owner ids. Use this when a read failed - \
                       the permissions usually say why. Owner ids are numbers; sshboard does not \
                       resolve them to names."
    )]
    pub async fn stat(
        &self,
        Parameters(request): Parameters<RemotePath>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let facts = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine.stat(Actor::Ai, &request.path).await.map_err(refuse)
            }),
        )
        .await?;

        serde_json::to_string(&serde_json::json!({
            "path": facts.path,
            "isDir": facts.is_dir,
            "size": facts.size,
            // **8 進数 4 桁の文字列**（`0644`）。数値で返すと先頭の 0 が落ちる。
            "permissions": facts.permissions,
            // UNIX 秒。**返してこないサーバーもある。**
            "modifiedUnixSeconds": facts.modified,
            "uid": facts.uid,
            "gid": facts.gid,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// ファイルを読む。
    ///
    /// **UTF-8 でない中身が実在します**（EUC-JP のログ・Issue 002）。
    /// 読めないバイトは U+FFFD へ置き換えたうえで、**置き換えた事実を伝えます。**
    #[tool(
        description = "Read one file from the connected server as text. Bytes that are not valid UTF-8 are replaced and the reply says so."
    )]
    pub async fn read_file(
        &self,
        Parameters(request): Parameters<RemotePath>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let bytes = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                // **上限で読むのをやめる。**丸ごと読んでから大きさを見ると、
                // 終わらないファイルや巨大なログでメモリを使い切る。
                engine
                    .read_file_capped(Actor::Ai, &request.path, MAX_BYTES as u64)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;

        // 上限より長く返ってきたら、超えている（本当の大きさは、読んでいないので分からない）。
        if bytes.len() > MAX_BYTES {
            return Err(ErrorData::invalid_params(
                format!("file is over sshboard's {MAX_BYTES} byte limit"),
                None,
            ));
        }

        let text = String::from_utf8_lossy(&bytes);
        let was_lossy = matches!(text, std::borrow::Cow::Owned(_));
        serde_json::to_string(&serde_json::json!({
            "path": request.path,
            "bytes": bytes.len(),
            "encodingWasLossy": was_lossy,
            "text": text,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// ディレクトリを（親ごと）作る。**囲いの中だけ**（D22）。
    #[tool(
        description = "Create a directory (and missing parents) on the connected server. Only inside the write directories a human configured for that connection."
    )]
    pub async fn make_directory(
        &self,
        Parameters(request): Parameters<RemotePath>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .ensure_dir(Actor::Ai, &request.path)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        Ok(format!("ready: {}", request.path))
    }

    /// 手元のファイルを 1 つ上げる。**囲いの中だけ**（D22）。
    #[tool(
        description = "Upload one local file to the connected server. Only inside the write directories a human configured for that connection. Overwrites the destination if it exists. Local secrets are refused: anything under ~/.ssh or sshboard's own settings directory, and any file that reads like a private key - ask the person to upload those from the screen."
    )]
    pub async fn upload_file(
        &self,
        Parameters(request): Parameters<UploadFile>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let local = std::path::PathBuf::from(&request.local_path);
        let engine = self.engine()?;
        let written = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .upload_file(Actor::Ai, &local, &request.remote_path)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        Ok(format!(
            "uploaded {written} bytes to {}",
            request.remote_path
        ))
    }

    /// 中身をその場で書いて上げる。**囲いの中だけ**（D22）。
    ///
    /// 設定ファイルのように、手元に実体が無いものを置くため。
    #[tool(
        description = "Write text to a file on the connected server. Only inside the write directories a human configured for that connection. Overwrites the destination if it exists."
    )]
    pub async fn write_file(
        &self,
        Parameters(request): Parameters<WriteFile>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let bytes = request.content.as_bytes();
        if bytes.len() > MAX_BYTES {
            return Err(ErrorData::invalid_params(
                format!(
                    "content is {} bytes, over sshboard's {MAX_BYTES} byte limit",
                    bytes.len()
                ),
                None,
            ));
        }
        let engine = self.engine()?;
        let written = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .upload_bytes(Actor::Ai, &request.remote_path, bytes)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        Ok(format!("wrote {written} bytes to {}", request.remote_path))
    }

    /// ファイルを 1 つ別の名前へ（Issue #27）。**移動元・移動先とも囲いの中だけ。**
    #[tool(
        description = "Rename or move one file on the connected server, e.g. to set it aside as \
                       `.bak`. Both `from` and `to` must be inside the write directories a human \
                       configured for that connection. Directories are refused, and an existing \
                       `to` is never overwritten."
    )]
    pub async fn rename_file(
        &self,
        Parameters(request): Parameters<RenameFile>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .rename_file(Actor::Ai, &request.from, &request.to)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        Ok(format!("renamed {} to {}", request.from, request.to))
    }

    /// ファイルを 1 つ消す（Issue #27）。**囲いの中だけ・ディレクトリは消さない。**
    #[tool(
        description = "Delete one file on the connected server. Only inside the write directories \
                       a human configured for that connection. Directories are refused; there is \
                       no recursive delete. This cannot be undone - if you might need the file \
                       again, use rename_file to set it aside instead."
    )]
    pub async fn remove_file(
        &self,
        Parameters(request): Parameters<RemotePath>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .remove_file(Actor::Ai, &request.path)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        Ok(format!("removed {}", request.path))
    }

    // --- 許可リストのコマンド（D3） -----------------------------------------

    /// 人が許したコマンドの一覧。**サーバーへは触りません。**
    ///
    /// **これが無いと AI は当てずっぽうで呼びます。**呼んで断られた分は
    /// 記録に残り、人が「本当に要ったもの」を足す材料になります（D3 追記）。
    #[tool(
        description = "List the commands a human has allowed sshboard to run for you, with the \
                       exact text each one runs. This list is empty until a person fills it in - \
                       that is normal, not a fault. You cannot add to it yourself. Touches no \
                       remote server."
    )]
    pub async fn list_readonly_commands(&self) -> Result<String, ErrorData> {
        self.show("list_readonly_commands").await?;

        let listed = self.engine()?.readonly_commands().map_err(refuse)?;
        serde_json::to_string(&serde_json::json!({
            "commands": listed,
            // **空だったときに、AI が行き止まりにならないように。**
            "howToAdd": "A person adds entries to readonly.toml. Ask them; you cannot add any.",
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// 許可された 1 本を走らせる（D3）。
    ///
    /// **引数で任意の文字列をシェルへ渡す口ではありません。**
    /// 渡せるのは一覧の識別子だけで、走るのは人が書いた文字列そのものです。
    #[tool(
        description = "Run one of the commands a human listed in sshboard's allowlist, chosen by \
                       its id. You cannot pass a command line, arguments, or a shell string - only \
                       an id from list_readonly_commands. If the id is not on the list it is \
                       refused and the refusal is shown to the person and written down; ask them \
                       to add it rather than looking for another way in."
    )]
    pub async fn run_readonly(
        &self,
        Parameters(request): Parameters<ReadonlyCommandId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .run_readonly(Actor::Ai, &request.command_id)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;

        let (out, out_cut) = capped(ran.out);
        let (err, err_cut) = capped(ran.err);
        serde_json::to_string(&serde_json::json!({
            "commandId": request.command_id,
            "stdout": out,
            // **空とは限らないし、空でも失敗しているとは限らない。**
            "stderr": err,
            // **返してこないサーバーもある。**分からないことを 0 と言わない。
            "exitCode": ran.status,
            "outputWasTruncated": out_cut || err_cut,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }
}

#[tool_router(router = probe_tool_router, vis = "pub")]
impl SshboardMcp {
    /// 空き容量（D3・用途別）。
    #[tool(
        description = "Report free disk space on the connected server (df). Read-only: sshboard \
                       builds the command, you cannot alter it."
    )]
    pub async fn disk_usage(
        &self,
        Parameters(request): Parameters<ConnectionId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine.disk_usage(Actor::Ai).await.map_err(refuse)
            }),
        )
        .await?;
        probe_json("disk_usage", ran)
    }

    /// プロセス一覧（D3・用途別）。
    #[tool(
        description = "List the processes running on the connected server (ps). Read-only: \
                       sshboard builds the command, you cannot alter it."
    )]
    pub async fn process_list(
        &self,
        Parameters(request): Parameters<ConnectionId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine.process_list(Actor::Ai).await.map_err(refuse)
            }),
        )
        .await?;
        probe_json("process_list", ran)
    }

    /// listen しているポート（D3・用途別）。
    #[tool(
        description = "List the TCP ports the connected server is listening on. Falls back to \
                       netstat where ss is missing. Read-only: sshboard builds the command."
    )]
    pub async fn network_listen(
        &self,
        Parameters(request): Parameters<ConnectionId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine.network_listen(Actor::Ai).await.map_err(refuse)
            }),
        )
        .await?;
        probe_json("network_listen", ran)
    }

    /// サービスの状態（D3・用途別）。
    #[tool(
        description = "Show the status of one systemd service on the connected server. You pass \
                       only the unit name - it is quoted, so it cannot become a second command. \
                       This reads the status; it does not start, stop or restart anything."
    )]
    pub async fn service_status(
        &self,
        Parameters(request): Parameters<ServiceName>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .service_status(Actor::Ai, &request.service)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        probe_json("service_status", ran)
    }

    /// いくつかのサービスの自動起動と稼働（2026-12-07・別の席から）。読むだけ。
    #[tool(
        description = "For several systemd services at once, read whether each starts on boot \
                       (is-enabled) and whether it is running now (is-active) - for example to \
                       check what will come back after a reboot. Pass up to 30 unit names; each \
                       is quoted, so none can become a command. Returns one row per unit with \
                       systemctl's own words (enabled / disabled / static / not-found, active / \
                       inactive / failed). Reads only; starts, stops and enables nothing."
    )]
    pub async fn services_overview(
        &self,
        Parameters(request): Parameters<ServiceNames>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .services_overview(Actor::Ai, &request.services)
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        serde_json::to_string(&serde_json::json!({
            "services": sshboard_engine::probes::parse_services_overview(&ran.out),
            "exitCode": ran.status,
            "stderr": ran.err,
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// ログの末尾（D3・用途別）。
    #[tool(
        description = "Read the last lines of one log file on the connected server (tail). The \
                       path is quoted, so it cannot become a command. This returns once - to \
                       keep watching a file, the person starts a follow on screen."
    )]
    pub async fn read_log(
        &self,
        Parameters(request): Parameters<ReadLog>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine
                    .read_log(Actor::Ai, &request.path, request.lines.unwrap_or(200))
                    .await
                    .map_err(refuse)
            }),
        )
        .await?;
        probe_json("read_log", ran)
    }
}

#[tool_router(router = search_tool_router, vis = "pub")]
impl SshboardMcp {
    /// 探す（D3・用途別）。
    #[tool(
        description = "Search the connected server for files by name, or for text inside files. \
                       You pass a directory to start from and a pattern - both are quoted, so \
                       neither can become a command. The search is bounded in depth and in how \
                       many hits come back, so a search from / will still return."
    )]
    pub async fn search(
        &self,
        Parameters(request): Parameters<Search>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let hits = request.hits.unwrap_or(100);
        // **大きな木を掘ると長くかかります。**取り消されたら待つのをやめます。
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                if request.in_contents.unwrap_or(false) {
                    engine
                        .search_content(Actor::Ai, &request.path, &request.pattern, hits)
                        .await
                } else {
                    engine
                        .search_names(Actor::Ai, &request.path, &request.pattern, hits)
                        .await
                }
                .map_err(refuse)
            }),
        )
        .await?;

        probe_json("search", ran)
    }

    /// 何が入っていて、どの版か（D3・用途別）。
    #[tool(
        description = "Report the operating system of the connected server and the versions of \
                       the language runtimes it has. A runtime that is absent is simply left out \
                       - that is not a failure, so do not go looking for a cause."
    )]
    pub async fn runtime_versions(
        &self,
        Parameters(request): Parameters<ConnectionId>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let ran = until_cancelled(
            &ct,
            engine.on(&request.connection_id, async {
                engine.runtime_versions(Actor::Ai).await.map_err(refuse)
            }),
        )
        .await?;
        probe_json("runtime_versions", ran)
    }
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct Search {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// どこから探すか。サーバー上の絶対パス。
    pub path: String,
    /// 名前で探すときはワイルドカード（`*.conf`）、中身で探すときは語。
    pub pattern: String,
    /// `true` でファイルの中身を探す。**省略すると名前で探す。**
    #[serde(default)]
    pub in_contents: Option<bool>,
    /// 何件まで返すか。**省略すると 100 件。**
    #[serde(default)]
    pub hits: Option<u32>,
}

/// 走らせた結果を返す形。**stderr も終了コードも捨てません。**
fn probe_json(tool: &str, ran: sshboard_engine::Ran) -> Result<String, ErrorData> {
    let (out, out_cut) = capped(ran.out);
    let (err, err_cut) = capped(ran.err);
    serde_json::to_string(&serde_json::json!({
        "tool": tool,
        "stdout": out,
        // **空とは限らないし、空でも失敗しているとは限らない。**
        "stderr": err,
        // **返してこないサーバーもある。**分からないことを 0 と言わない。
        "exitCode": ran.status,
        "outputWasTruncated": out_cut || err_cut,
    }))
    .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

/// `services_overview` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ServiceNames {
    /// どの接続で読むか。`list_connections` / `session_status` の識別子。
    pub connection_id: String,
    /// systemd のユニット名（30 個まで）。
    pub services: Vec<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ServiceName {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// systemd のユニット名（`nginx` / `postfix.service`）。
    pub service: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadLog {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// サーバー上の絶対パス。
    pub path: String,
    /// 末尾から何行返すか。**省略すると 200 行。**
    #[serde(default)]
    pub lines: Option<u32>,
}

/// 1 回の出力で返す上限。**AI の文脈を丸ごと食わせない。**
/// 実測でここに当たったら、分割して返す形を入れて上げる（YAGNI）。
const MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// 長い出力を切る。**切ったことを隠しません**（呼ぶ側が印を返します）。
fn capped(text: String) -> (String, bool) {
    if text.len() <= MAX_OUTPUT_BYTES {
        return (text, false);
    }

    // 文字の途中で切らない。**壊れた文字を返すと、原因の分からない化けになる。**
    let mut end = MAX_OUTPUT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadonlyCommandId {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// `list_readonly_commands` が返す識別子。**コマンドそのものではありません。**
    pub command_id: String,
}

#[cfg(test)]
mod tests {
    use super::{capped, refuse, MAX_OUTPUT_BYTES};
    use sshboard_engine::{EngineError, SshError};

    /// **AI へ返す文は、エンジンの文のまま。**
    ///
    /// 人の画面は、断った理由を符丁で受けて自分の言語の文にします。
    /// **それは画面だけの話です** —— AI には、次に何を呼べばよいかまで書いた今までの文を返します。
    /// ここが変わると、AI は手掛かり（ツール名）を失います。
    #[test]
    fn the_ai_still_gets_the_engine_wording_with_its_next_step() {
        let two = refuse(EngineError::ConsoleAmbiguous { open: 2 });
        assert!(
            two.message.contains("端末が 2 本あります"),
            "{}",
            two.message
        );
        assert!(two.message.contains("list_consoles"), "{}", two.message);

        let waiting = refuse(EngineError::ConsoleApprovalNeeded);
        assert!(
            waiting.message.contains("await_answer"),
            "{}",
            waiting.message
        );

        let held = refuse(EngineError::ConsoleHeldByOther {
            holder: "人".to_owned(),
        });
        assert!(
            held.message.contains("端末は人が握っています"),
            "{}",
            held.message
        );
    }

    /// 種類を分けた断り（既に在る・ディレクトリ）も、AI が読む文は前と同じ。
    #[test]
    fn the_ai_still_reads_the_same_sentence_for_file_refusals() {
        let exists = refuse(EngineError::Ssh(SshError::AlreadyExists(
            "/srv/app/b.conf".to_owned(),
        )));
        assert_eq!(
            exists.message,
            "コマンドが通りません: /srv/app/b.conf は既に在ります。\
             上書きしません（先に別の名前へ退避してください）"
        );

        let missing = refuse(EngineError::Ssh(SshError::NoSuchPath(
            "/srv/app/gone.conf".to_owned(),
        )));
        assert_eq!(missing.message, "/srv/app/gone.conf はありません");
    }

    /// 値の断りは、画面の側で符丁を足しても、AI が読む文は一字も変わらない。
    ///
    /// 人の画面は「sudo のパスワード抜きの今後も許可」と「足すと読めなくなる一覧」に
    /// 自分の言語の文を持ちました。**それは画面だけの話です** —— AI へは、エンジンが組んだ文をそのまま返します
    /// （出先からの登録は、同じ断りを AI が読みます）。
    #[test]
    fn the_ai_still_reads_a_refused_value_word_for_word() {
        let broken = "TOML parse error at line 3, column 1";
        let unparsable = refuse(EngineError::BadArgument(broken.to_owned()));
        assert_eq!(unparsable.message, broken);

        let exists = "restart-app は既に在ります。**上書きしません** —— 直すなら人が operations.toml を開いてください";
        let twice = refuse(EngineError::BadArgument(exists.to_owned()));
        assert_eq!(twice.message, exists);
        assert_eq!(twice.code, rmcp::model::ErrorCode::INVALID_PARAMS);
    }

    /// 返事が無くて打ち切った断りも、種類を分けただけで、AI が読む文は前と同じ。
    #[test]
    fn the_ai_still_reads_the_same_sentence_when_the_server_goes_silent() {
        let silent = refuse(EngineError::Ssh(SshError::Silent { seconds: 120 }));

        assert_eq!(
            silent.message,
            "コマンドが通りません: 120 秒のあいだ、相手から何も返ってきませんでした。打ち切りました"
        );
    }

    #[test]
    fn short_output_comes_back_whole() {
        let (text, cut) = capped("uptime".to_string());

        assert_eq!(text, "uptime");
        assert!(!cut);
    }

    #[test]
    fn long_output_is_cut_and_says_so() {
        let (text, cut) = capped("a".repeat(MAX_OUTPUT_BYTES + 10));

        assert_eq!(text.len(), MAX_OUTPUT_BYTES);
        assert!(cut, "切ったことを伝えていない");
    }

    #[test]
    fn cutting_never_splits_a_character_in_half() {
        // **化けた文字を返すと、原因が出力なのか通信なのか分からなくなる。**
        let (text, cut) = capped("あ".repeat(MAX_OUTPUT_BYTES));

        assert!(cut);
        assert!(text.len() <= MAX_OUTPUT_BYTES);
        assert!(text.chars().all(|c| c == 'あ'), "文字が壊れている");
    }

    /// **取り消されたら、待つのをやめる**（Issue #31 の③）。
    ///
    /// MCP には `notifications/cancelled` が在り、rmcp はそれを受けて札を倒します。
    /// **待っている側がその札を見ていなければ、倒されても待ち続けます** ——
    /// 「止める手段が無い」と報告された形がこれです。
    #[tokio::test]
    async fn a_cancelled_call_stops_waiting_instead_of_hanging() {
        let ct = super::CancellationToken::new();
        ct.cancel();

        // **絶対に返らない仕事。**札を見ていなければ、ここで永久に止まります。
        let never = std::future::pending::<Result<(), rmcp::ErrorData>>();
        let said = super::until_cancelled(&ct, never)
            .await
            .expect_err("止まらなかった");

        assert!(
            said.message.contains("cancelled"),
            "止めたことを言えていない: {}",
            said.message
        );
        // **「相手はまだ走っているかもしれない」を言うこと。**
        // 黙って止めると、AI は「終わった」と読んで二度打ちします。
        assert!(
            said.message.contains("still be running"),
            "相手が残っている可能性を言っていない: {}",
            said.message
        );
    }

    /// **取り消されていなければ、そのまま通す。**
    #[tokio::test]
    async fn work_that_finishes_first_comes_through_untouched() {
        let ct = super::CancellationToken::new();
        let done = super::until_cancelled(&ct, async { Ok::<_, rmcp::ErrorData>(42) })
            .await
            .expect("通らなかった");

        assert_eq!(done, 42);
    }

    /// **途中で倒されたら、その場でやめる。**
    #[tokio::test]
    async fn a_call_cancelled_midway_does_not_wait_for_the_work() {
        let ct = super::CancellationToken::new();
        let later = ct.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            later.cancel();
        });

        let slow = async {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            Ok::<_, rmcp::ErrorData>(())
        };
        let began = std::time::Instant::now();
        let said = super::until_cancelled(&ct, slow).await;

        assert!(said.is_err(), "30 秒待ってしまった");
        assert!(
            began.elapsed() < std::time::Duration::from_secs(5),
            "倒されたのに待ち続けた: {:?}",
            began.elapsed()
        );
    }
}

/// 開いている接続を JSON にする。**ホストも利用者名も入りません。**
fn render(opened: &sshboard_engine::Opened) -> Result<String, ErrorData> {
    serde_json::to_string(&serde_json::json!({
        "open": true,
        "connection": opened,
    }))
    .map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct HowMany {
    /// 何件まで返すか。省略すると 40 件、上限は 200 件。
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct MaybeConnectionId {
    /// 省略すると、いま操作の宛先になっているもの。
    #[serde(default)]
    pub connection_id: Option<String>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ConnectionId {
    /// `list_connections` が返す識別子。
    pub connection_id: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RemotePath {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// サーバー上の絶対パス。
    pub path: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct UploadFile {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// 手元のファイルのパス。**sshboard が動いている機械の上。**
    pub local_path: String,
    /// 置き先の絶対パス。**書き込み許可ディレクトリの下だけ。**
    pub remote_path: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct WriteFile {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// 置き先の絶対パス。**書き込み許可ディレクトリの下だけ。**
    pub remote_path: String,
    /// 書く中身。
    pub content: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RenameFile {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    pub connection_id: String,
    /// 今の絶対パス。**書き込み許可ディレクトリの下だけ。**
    pub from: String,
    /// 新しい絶対パス。**書き込み許可ディレクトリの下だけ。既にあれば断る。**
    pub to: String,
}

// --- 端末（D29） -------------------------------------------------------------

/// 一度に打てる上限。**貼り付け事故を小さくする。**
const MAX_TYPED: usize = 4096;

/// `about_sshboard` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct AboutRequest {
    /// 前に見た版（`0.1.9` のような形）。**それより後のぶんだけ**返ります。
    /// 省くと全部。**知らない版を渡すと断ります**（黙って空を返しません）。
    #[serde(default)]
    pub since: Option<String>,
}

/// **AI へ名乗る文言。**設定にせず、ここに直書きします ——
/// 「AI に何を約束しているか」の文言なので、**コードと同じ扱いで読まれるべき**です。
const WHAT_THIS_IS: &str = "\
sshboard is a desktop app where a person and an AI agent share ONE SSH session to a \
server. The person watches the same screen you are working on. It exists for servers \
that are administered by hand - the kind with no CI, no container, and a person who \
logs in with WinSCP or Tera Term.";

const HOW_IT_WORKS: &str = "\
Every operation - yours and the person's - goes through one engine and one SSH \
connection per server. There is no hidden session: if you do something, it appears on \
their screen. Several connections can be open at once. Every tool that touches a server \
takes connection_id and goes to that connection only - never to whichever tab the person \
happens to have focused. Use session_status to see what is open.";

const WHAT_YOU_CAN_DO: &str = "\
Read anywhere the login user can read (list_directory, read_file, stat, search, \
read_log, disk_usage, process_list, service_status, network_listen, runtime_versions). \
Run commands the person listed in readonly.toml, by id (run_readonly). Write, but only \
under the directories the person listed for that connection (write_file, upload_file, \
make_directory). Use the shared terminal, after asking (console_open). Run \
state-changing operations the person listed in operations.toml, by id, after they \
approve each run (run_operation). When the person is away from the screen, operations \
they marked `remote = true` can be approved with the 6 digits from their authenticator \
app, which they give you in the conversation (approve_with_code) - you never make the code. \
A draft you proposed can also be registered from away, but with a DIFFERENT code: the \
person keeps two entries in their app, `sshboard` for approving a run and \
`sshboard-register` for registering a draft, and neither code works for the other purpose. \
They read the full text in your propose_operation result and answer with the register \
code. Ask for the code of the purpose you need and never describe one as the other. If \
they have no register entry, new operations are registered at the screen only. \
Use a password the person saved in sshboard's password manager WITHOUT reading it: \
list_saved_logins returns titles only, and use_saved_login has sshboard type that entry's \
password into the console you hold (or into a run_operation password question). The \
person confirms each single use in a dialog that names the title and the target; you get \
back only that it was typed. From away it takes two calls: `away: true` returns the \
sentence the person must read plus a fingerprint, and they answer with that fingerprint \
and the code of a third entry, `sshboard-password`. It works only at a password prompt and \
only while the password manager is still unlocked on the desk machine. A request the \
person declined cannot be put up again for two minutes. What was typed is masked (********) if the remote echoes it.";

const WHAT_YOU_CANNOT_DO: &str = "\
There is no tool that takes a shell command string - by design. You pass ids from lists \
a person wrote; you never compose the command. Both lists ship EMPTY, so until someone \
writes them you can run nothing: that is the intended state, not a fault - say which id \
you wanted and let them decide. You cannot write outside the listed directories, and \
that list is empty by default too. Inside them you may rename or delete one file at a \
time (never a directory, never across the fence). You cannot chmod, chown, or restart \
services. You cannot download to the person's machine - for small results such as a \
few CSV files, read them with read_file and write them yourself on your side. Keystrokes a \
person types in the terminal are not recorded anywhere. You cannot read or set \
any passphrase, password, or token - if one is needed, ask the person and it goes \
straight from their screen to the server (or, for a login they saved, use_saved_login \
types it without showing it to you - do not try to make the server reveal it). You never see host names, IP addresses, user \
names, or key paths: connections have ids and names only, and it must stay that way in \
anything you write, quote, or screenshot.";

/// `run_operation` の引数。**識別子だけ**（コマンドは渡せません・D3）。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct OperationId {
    /// どの接続で動かすか。`list_connections` / `session_status` の識別子。
    ///
    /// **必ず名指しします。**画面で人が押しているタブには頼りません
    /// （押されたタブへ黙って届いた・2026-11-11）。
    pub connection_id: String,
    /// `operations.toml` に人が書いた id。
    pub operation_id: String,
    /// **`run` に `{file}` が在る操作だけ。**書き込み先の下のパスを 1 つ（2026-11-16）。
    ///
    /// 引用符で包んで埋めます。書き込み先の外は断ります。
    #[serde(default)]
    pub file: Option<String>,
}

/// `propose_operation` の引数。
///
/// **これは実行の要求ではありません。**人へ出す提案で、
/// **書くのは画面（GUI）**です。AI に `operations.toml` を書く道はありません。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ProposeOperation {
    /// 付けたい id。**短く、何をするか分かる名前**（`httpd-reload` など）。
    pub operation_id: String,
    /// **実際に打つ文字列。**人はこれを 1 文字も省略せずに読みます。
    pub run: String,
    /// なぜ要るのか。**人が読んで判断するための説明。**
    pub description: String,
    /// 1 時間あたりの上限。**1 以上**（上限の無い操作は登録できません）。
    pub max_per_hour: u32,
}

/// `withdraw_proposal` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct WithdrawProposal {
    /// 取り下げる問いの id。**`propose_operation` で出した id、または `run_operation` に渡した id。**
    pub operation_id: String,
}

/// `show_view` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ShowViewRequest {
    /// `connections` / `files` / `console` / `band` / `diag` のどれか。
    pub view: String,
    /// `files` だけ：どの接続のファイルを出すか。`path` か `select` を渡すときは必須。
    #[serde(default)]
    pub connection_id: Option<String>,
    /// `files` だけ：開くフォルダ（サーバー側の絶対パス）。
    #[serde(default)]
    pub path: Option<String>,
    /// `files` だけ：開いたフォルダの中で選んでおくファイルの名前（1 つ・パスではなく名前）。
    #[serde(default)]
    pub select: Option<String>,
}

/// `console_open` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct OpenConsole {
    /// どの接続で開くか。**省略すると、人の画面が向いている接続**（D60）。
    pub connection_id: Option<String>,
    /// 桁数。**省略すると 80。**
    pub cols: Option<u32>,
    /// 行数。**省略すると 24。**
    pub rows: Option<u32>,
}

/// `console_type` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct TypeIntoConsole {
    /// 打ち込む文字列。**改行を入れないと実行されません**（本物の端末と同じ）。
    pub text: String,
    /// **端末の番号**（`list_consoles` に出ます）。これが最優先。
    pub console_id: Option<u64>,
    /// どの接続の端末へ打つか。**省略すると、人の画面が向いている接続**（D60）。
    ///
    /// **あなたが握っていない端末へは打てません。**人が握っている面へ
    /// 打とうとすると断られます（D29）。
    pub connection_id: Option<String>,
}

#[tool_router(router = console_tool_router, vis = "pub")]
impl SshboardMcp {
    /// 端末を握る（D29）。
    #[tool(
        description = "Ask the person at the screen for the interactive console on the connected \
                       server. **They must allow it before you get it.** If it needs approval, \
                       it puts the question in front of them and **waits right there (up to 5 \
                       minutes) until they press a button** - when they allow it, this same call \
                       opens the console, so do not call it again; when they refuse, it says so, \
                       and you must not ask again unless they tell you to. Only if nobody answers \
                       in time does it return \"approval needed\" with the question still on \
                       screen - then wait with await_answer rather than stopping. \
                       sshboard shares one console between you and them, and only one side may \
                       type at a time - while you hold it, their typing is locked, and they see \
                       on screen that you are holding it. They can take it back at any moment, \
                       and their Stop always works. If they do, your next keystroke is refused: \
                       that is them intervening, not a fault. Say so and ask, rather than trying \
                       to take it back."
    )]
    pub async fn console_open(
        &self,
        Parameters(request): Parameters<OpenConsole>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let cols = request.cols.unwrap_or(80).clamp(20, 500);
        let rows = request.rows.unwrap_or(24).clamp(5, 200);
        let engine = self.engine()?;
        // **名前で指せます**（D60）。言わなければ、人の画面が向いている接続。
        let on = engine
            .console_where(request.connection_id.as_deref())
            .await
            .ok_or_else(|| refuse(sshboard_engine::EngineError::NotConnected))?;
        // **尋ねたら、人が押すまでその場で待つ**（2026-12-02）。押されたらそのまま握る。
        let opened = until_cancelled(&ct, async {
            engine
                .console_asking(ASK_WAIT, || {
                    engine.console_open(Actor::Ai, Some(&on), cols, rows)
                })
                .await
                .map_err(refuse)
        })
        .await?;
        // **黙って別のシェルになるのが一番危ない**（Issue #21）。
        // 受け取ったのか、新しく立てたのかを必ず言います。
        let how = match opened {
            sshboard_engine::ConsoleOpened::TookOver => {
                "You took over the shell that was already running - whatever the person set up \
                 (su, working directory, environment, running jobs) is still there."
            }
            sshboard_engine::ConsoleOpened::Fresh => {
                "**This is a new shell.** Anything the person had set up in an earlier one \
                 (su, working directory, environment) is not here."
            }
        };
        Ok(format!(
            "console opened on {on} ({cols}x{rows}). {how} Read the output with read_stream. \
             It stays on {on} even if the focus moves to another connection."
        ))
    }

    /// 打ち込む。**握っているときだけ。**
    #[tool(
        description = "Type into the console you are holding. The text goes to the shell exactly \
                       as given - include a newline to run it. Read what came back with \
                       read_stream. Refused if the person has taken the console back."
    )]
    pub async fn console_type(
        &self,
        Parameters(request): Parameters<TypeIntoConsole>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let bytes = request.text.as_bytes();
        if bytes.len() > MAX_TYPED {
            return Err(ErrorData::invalid_params(
                format!("一度に打てるのは {MAX_TYPED} バイトまでです"),
                None,
            ));
        }
        let engine = self.engine()?;
        // **番号が最優先**（D60）。同じサーバに 2 本開いている日は、
        // 番号でしか区別できません。
        if let Some(id) = request.console_id {
            until_cancelled(&ct, async {
                engine
                    .console_type_into(Actor::Ai, id, bytes)
                    .await
                    .map_err(refuse)
            })
            .await?;
            return Ok(format!(
                "typed {} bytes into console #{id}. Read what came back with read_console #{id}.",
                bytes.len()
            ));
        }
        let on = engine
            .console_where(request.connection_id.as_deref())
            .await
            .ok_or_else(|| refuse(sshboard_engine::EngineError::ConsoleNotOpen))?;
        until_cancelled(&ct, async {
            engine
                .console_type(Actor::Ai, Some(&on), bytes)
                .await
                .map_err(refuse)
        })
        .await?;
        Ok(format!(
            "typed {} bytes into the console on {on}. \
             Read what came back with read_console on {on}.",
            bytes.len()
        ))
    }

    /// **開いている端末ぜんぶ**（D60）。人が開いた分も含めて出す。
    ///
    /// **ここが「人と同じ視点に立つ」の入口です**（PRD §4-0）。
    /// 人は 2 画面・3 画面を目で見て作業しています。AI がそれを見られなければ、
    /// 「端末が増えた」だけで、見えているものは増えていません。
    #[tool(
        description = "List every console currently open, including the ones the person opened \
                       themselves: which connection each is on, who is holding it, and which one \
                       the person's screen is pointed at, and its number. Read any of them with \
                       read_console, and pass that number when a connection has more than one \
                       console. **Numbers are never reused**, so a number you remember never \
                       starts pointing at a different shell. \
                       `personIsLookingAtIt` and `personIsTypingIntoIt` are what the screen \
                       reported: **null means the screen has not said**, which is not the same \
                       as the person not looking. Touches no remote server and shows nothing on \
                       their screen."
    )]
    pub async fn list_consoles(&self) -> Result<String, ErrorData> {
        self.show("list_consoles").await?;

        let engine = self.engine()?;
        let open = engine.console_list().await;
        let focused = engine.active().await.map(|open| open.id);
        // **画面が言ったことだけを答えます**（PRD §4-0・2026-10-07）。
        //
        // 言っていなければ `null` —— 「分からない」と「見えていない」を混ぜません。
        // **混ぜると、画面の無い所で「人は見ていません」と言い切る**ことになります。
        //
        // これが無かった間は「宛先の接続かどうか」で答えており、
        // **同じサーバに 2 枚開くと両方 true**、タブに隠れた 3 枚目も true でした。
        let on_screen = engine.on_screen().await;
        let mine = open
            .iter()
            .find(|held| held.holder == Actor::Ai)
            .map(|held| held.connection.clone());
        let mine_id = open
            .iter()
            .find(|held| held.holder == Actor::Ai)
            .map(|held| held.id);

        let rows: Vec<serde_json::Value> = open
            .iter()
            .map(|held| {
                serde_json::json!({
                    // **番号。**read_console / console_type でこれを指します。
                    // **使い回されません** —— 閉じた番号が別の端末を指すことはない。
                    "id": held.id,
                    "connection": held.connection,
                    "holder": match held.holder {
                        Actor::Human => "human",
                        Actor::Ai => "ai",
                    },
                    // **人の画面にこの面が見えているか。**見えていない面へ打つと、
                    // 「人が見ている前で動く」という前提が崩れます（D29）。
                    // **`null` は「画面がまだ言っていない」**（見えていない、ではありません）。
                    "personIsLookingAtIt": on_screen
                        .as_ref()
                        .map(|screen| screen.shown.contains(&held.id)),
                    // **人が打っている面か。**見えていても、打つ先は 1 つです。
                    "personIsTypingIntoIt": on_screen
                        .as_ref()
                        .map(|screen| screen.typing_into == Some(held.id)),
                })
            })
            .collect();

        serde_json::to_string(&serde_json::json!({
            "open": rows,
            // **最初の 1 本**（前からの形のまま残す）。接続ごとに 1 本握れるので、
            // 全部は `youHoldAll` に並べます（D60 改・2026-11-17）。
            "youHold": mine,
            "youHoldConsole": mine_id,
            "youHoldAll": open
                .iter()
                .filter(|held| held.holder == Actor::Ai)
                .map(|held| serde_json::json!({ "id": held.id, "connection": held.connection }))
                .collect::<Vec<_>>(),
            // **人の画面が向いている接続**（端末の面に限らない話）。
            "personIsLookingAt": focused,
            // **いま画面に並んでいる端末の番号。**`null` は画面がまだ言っていない。
            "onScreen": on_screen.as_ref().map(|screen| screen.shown.clone()),
            "personIsTypingInto": on_screen.as_ref().and_then(|screen| screen.typing_into),
        }))
        .map_err(|error| ErrorData::internal_error(error.to_string(), None))
    }

    /// **1 本分の出力だけ**を読む（D60）。
    ///
    /// `read_stream` は「いまの宛先」を返します。**どれが宛先かに関わらず
    /// 名前で読める口**が無いと、AI は人にタブを動かしてもらうしかありません。
    #[tool(
        description = "Read the plain-text tail of ONE console's output - including a console the \
                       person opened and is using. Name it by `console_id` (from list_consoles), \
                       or by `connection_id` when that connection has only one console. \
                       **Only what that shell said**: output from run_readonly, read_log and the \
                       other purpose-built tools does not appear here, so you can tell the shell \
                       apart from the tools. Never contains ANSI escapes. This does not move the \
                       person's screen and does not take the console."
    )]
    pub async fn read_console(
        &self,
        Parameters(request): Parameters<ReadConsole>,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;

        // **番号が最優先。**番号で指されたら、接続のことは考えません ——
        // 同じサーバに 2 本開いている日に、番号が無いと区別できません（D60）。
        if let Some(id) = request.console_id {
            self.show(&format!("read_console #{id}")).await?;
            return engine.console_tail_of(id).await.ok_or_else(|| {
                ErrorData::invalid_params(
                    format!(
                        "there is no console #{id}. Call list_consoles to see what is open \
                         (numbers are never reused, so a closed one never comes back)."
                    ),
                    None,
                )
            });
        }

        let Some(connection) = request.connection_id.as_deref() else {
            return Err(ErrorData::invalid_params(
                "name the console: pass console_id (from list_consoles) or connection_id."
                    .to_string(),
                None,
            ));
        };
        self.show(&format!("read_console {connection}")).await?;

        // **知らない接続に空を返さない。**空は「何も出ていない」とも読めてしまい、
        // AI は打ち続けます。**開いていないなら、開いていないと言います。**
        let open = engine.open_connections().await;
        if !open.iter().any(|held| held.id == connection) {
            return Err(ErrorData::invalid_params(
                format!("{connection} is not open. Call session_status to see what is."),
                None,
            ));
        }
        // **端末だけの出力**（Issue #21）。接続ごとの出力を返すと、
        // 用途別ツールの出力が混ざり、「シェルが言ったこと」と区別できません。
        engine
            .console_tail(Some(connection))
            .await
            .map_err(refuse)?
            .ok_or_else(|| {
                ErrorData::invalid_params(
                    format!(
                        "no console is open on {connection}. Open one with console_open, \
                         or read the whole connection's output with read_stream."
                    ),
                    None,
                )
            })
    }

    /// 手を離す（D29）。**握ったまま離さない、を作らない。**
    #[tool(
        description = "Let go of the console and close the shell. Do this when you are done, so \
                       the person is not left locked out. Never fails."
    )]
    pub async fn console_stop(&self) -> Result<String, ErrorData> {
        // **自分が握っている分だけ**（D29）。人の端末は止められません。
        let engine = self.engine()?;
        // **自分が握っている 1 本**を止めます（D60）。宛先が別の接続へ
        // 動いていても、**自分の握りを離せる**ようにします ——
        // 離せないと、AI が握ったまま人が締め出されます。
        let mine = engine
            .console_list()
            .await
            .into_iter()
            .find(|held| held.holder == Actor::Ai);
        let Some(mine) = mine else {
            return Ok("no console was held".to_string());
        };
        // **番号で止めます。**接続の名前で止めると、同じサーバに 2 本ある日に
        // **どちらが止まるか言えません。**
        engine
            .console_stop_of(Actor::Ai, mine.id)
            .await
            .map_err(refuse)?;
        Ok(format!(
            "console #{} on {} released",
            mine.id, mine.connection
        ))
    }

    /// **シェルを閉じずに人へ返す**（2026-10-26）。AI の力を狭める向きなので、ここに置きます。
    #[tool(
        description = "Hand the console back to the person WITHOUT closing the shell. Use this \
                       when it is the person's turn to type - for example they want to `su -` \
                       or check something - and you will continue afterwards in the same shell. \
                       After this you cannot type until the person presses [Hand to the AI] on \
                       their screen, or you ask again with console_open and they allow it. \
                       Use console_stop instead when you are completely done. Never fails."
    )]
    pub async fn console_release(&self) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        // **自分が握っている 1 本**を返します（D60）。宛先が動いていても返せるように。
        let mine = engine
            .console_list()
            .await
            .into_iter()
            .find(|held| held.holder == Actor::Ai);
        let Some(mine) = mine else {
            return Ok("no console was held".to_string());
        };
        engine
            .console_release(Actor::Ai, Some(&mine.connection))
            .await
            .map_err(refuse)?;
        Ok(format!(
            "console #{} on {} handed back to the person; the shell is still open",
            mine.id, mine.connection
        ))
    }
}

/// `read_console` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ReadConsole {
    /// **端末の番号**（`list_consoles` に出ます）。これが最優先。
    ///
    /// **同じサーバに 2 本開いている日は、番号でしか区別できません**（D60）。
    /// 番号は使い回されないので、**閉じた端末の番号が別の端末を指すことはありません。**
    pub console_id: Option<u64>,
    /// どの接続の面を読むか。**識別子だけ**（ホスト名は受け取りません）。
    ///
    /// その接続に端末が 2 本以上あるときは断ります。**番号で指してください。**
    pub connection_id: Option<String>,
}

/// `approve_with_code` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct CodeFromPerson {
    /// **人が打ち返した 6 桁そのまま。**エージェントが作ったり当て推量したりしない。
    pub code: String,
    /// **この 6 桁の用途。**`run`（省略時）は待っている操作の実行の許可で、人の認証アプリの
    /// `sshboard` の数字。`register` は待っている提案の登録で、`sshboard-register` の数字。
    /// **2 つは別の項目・別の数字**で、片方はもう片方を通さない。
    /// 保存したパスワードを使う 6 桁（`sshboard-password`）は、ここではなく
    /// `use_saved_login` の `away_code` に渡す。
    pub purpose: Option<String>,
    /// 登録のときだけ、任意。`registersAs` に添えられた 4 文字の指紋。渡して合わなければ
    /// 断る（読んだあとで中身が変わった）。**エージェントにも見えるので、守りには数えない。**
    /// `purpose` を省いてこれだけ渡すと、登録として扱う（前の版の呼び方）。
    pub fingerprint: Option<String>,
}

/// `await_answer` の引数。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct AwaitAnswer {
    /// 何秒まで待つか。**省略したら 50**（席の呼びの上限より短く）。1〜300 へ丸めます。
    ///
    /// **上限を置くのは、人がその場に居ないことがあるから**です。
    /// 永久に待てる口にすると、**AI が黙って固まったのと区別が付きません。**
    pub timeout_secs: Option<u32>,
}
