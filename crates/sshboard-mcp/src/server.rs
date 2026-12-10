//! アプリに同居する MCP サーバー本体（decisions D8）。
//!
//! **ツールは帯へ載せてからでないと応答を返さない。**
//! 返してから画面が追いつく形にすると、AI は人より先に動けてしまう。
//! それは PRD §4-2 の「誰が触ったかが画面に出る」を満たさない。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, CustomNotification, JsonObject, ListResourcesResult,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    Resource, ResourceContents, ResourceUpdatedNotificationParam, ServerCapabilities, ServerConfig,
    ServerNotification, SubscribeRequestParams,
};
use rmcp::service::{NotificationContext, RequestContext, RoleServer};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler};
use serde::Deserialize;
use sshboard_band::{Actor, Band, DeliveryOutcome};
use sshboard_connections::{
    ConnectionEntry, ConnectionSummary, Connections, ConnectionsWatch, Elevation,
};
use sshboard_engine::Engine;
use sshboard_stream::OutputStream;

/// 繋いだ瞬間に AI へ渡る文言（D49）。**短く保つこと** ——
/// ここは呼ばれなくても毎回文脈に載ります。
const INSTRUCTIONS: &str = "\
sshboard shares ONE SSH session between you and a person who watches the same screen. \
Everything you do appears there; there is no hidden session.\n\
\n\
There is no tool that takes a shell command string. You pass ids from lists a person \
wrote (readonly.toml for reading, operations.toml for anything that changes state), and \
you write only under directories they listed. All of those lists ship EMPTY. Being able \
to run nothing is the intended starting state, not a fault - name the id or path you \
wanted and let the person decide, rather than reporting sshboard as broken or asking \
them to paste server output to you.\n\
\n\
Connections have ids and names only. You never see host names, IP addresses, user \
names, or key paths, and must not put such things in what you write or quote.\n\
\n\
The person's saved passwords are never shown to you. list_saved_logins gives titles \
only; use_saved_login has sshboard type one where you are working, after the person \
confirms that single use, and tells you only that it was typed.\n\
\n\
Once a connection is open, leave it open when your work is done. Opening it may have \
cost the person a password, a user switch or an approval; disconnect only when they ask.\n\
\n\
Call about_sshboard for the full picture, what you may and may not do, and what changed \
in each version.";

/// 撮った画像の長辺の既定値。**dbboard と揃える**（同じ操作感にする）。
const DEFAULT_MAX_EDGE: u32 = 1400;

/// **待ちの状態を置く場所**（Issue #29）。
///
/// AI は `read_resource` でここを読み、購読すれば
/// **人が答えた瞬間に `notifications/resources/updated` が届きます。**
/// 中身は `pending_status` と同じものです ——
/// **2 つ作ると、片方だけ直る日が来ます**（D39）。
pub const PENDING_URI: &str = "sshboard://pending";

/// 帯が受け取りを返すまで待つ上限。
/// 画面が固まっていることを、ここで初めて検出する。
pub const DEFAULT_ACK_TIMEOUT: Duration = Duration::from_secs(2);

/// MCP から来た操作を帯へ流してから実行する殻。
#[derive(Clone)]
pub struct SshboardMcp {
    band: Band,
    /// 追尾している出力。**GUI と同じ 1 本**（PRD §4-1）。
    stream: Arc<OutputStream>,
    /// 接続一覧の置き場所。`None` なら OS の既定の場所。
    connections_path: Option<PathBuf>,
    /// 一覧が変わったことを画面へ押し出す口。
    /// **無ければ通知しないだけ**（ヘッドレスのテストではそれでよい）。
    connections_watch: Option<Arc<ConnectionsWatch>>,
    /// サーバーへ触るための唯一の経路（PRD §4-1）。
    /// **無ければ SSH 系のツールが「繋げません」と正直に断るだけ**で、
    /// 帯・出力・接続一覧のツールはそのまま使える（ヘッドレスのテストがそれ）。
    engine: Option<Arc<Engine>>,
    /// 画面を撮る口（D26）。**無ければ「画面がありません」と正直に断る。**
    /// ヘッドレスのテストは、これが無いまま走る。
    capture: Option<Arc<dyn crate::capture::WindowCapture>>,
    /// 人の画面を動かす口（D44）。**無ければ「画面がありません」と正直に断る。**
    /// ヘッドレスのテストは、これが無いまま走る。
    view: Option<Arc<dyn crate::view::ShowView>>,
    ack_timeout: Duration,
    /// **購読されている資源**（Issue #29）。
    ///
    /// 購読されていないものを push すると、**要らないクライアントの口を埋めます。**
    /// MCP もそう決めています。
    subscribed: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
    tool_router: ToolRouter<Self>,
}

impl SshboardMcp {
    pub fn new(band: Band, stream: Arc<OutputStream>) -> Self {
        Self::with_ack_timeout(band, stream, DEFAULT_ACK_TIMEOUT)
    }

    pub fn with_ack_timeout(band: Band, stream: Arc<OutputStream>, ack_timeout: Duration) -> Self {
        Self {
            band,
            stream,
            connections_path: None,
            connections_watch: None,
            engine: None,
            capture: None,
            view: None,
            ack_timeout,
            subscribed: Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new())),
            // 帯・出力・接続一覧の口と、サーバーへ触る口。**同じ 1 つのサーバーに載る。**
            tool_router: Self::tool_router()
                + Self::ssh_tool_router()
                + Self::console_tool_router()
                // 用途別の読み取り（D3）。**任意コマンドを作らずに済ませる方の半分。**
                + Self::probe_tool_router()
                + Self::search_tool_router()
                + Self::check_tool_router()
                // 保存したパスワードを、読まずに使う口。**返すのは題と、打ったかどうかだけ。**
                + Self::login_tool_router()
                // エージェント専用カーソル（2026-11-12）。**画面の中だけ。**人のマウスは使わない。
                + Self::screen_tool_router(),
        }
    }

    /// サーバーへ触る経路を渡す。**これが無いと SSH 系のツールは動かない。**
    ///
    /// **接続一覧の置き場所も、ここで実行体に合わせる。**
    /// 別々に持たせると、`list_connections` が見ている一覧と `connect` が引く一覧が
    /// 食い違いうる。**実際にテストで食い違った。**
    pub fn with_engine(mut self, engine: Arc<Engine>) -> Self {
        self.connections_path = Some(engine.connections_path().to_path_buf());
        self.engine = Some(engine);
        self
    }

    /// サーバーへ触る経路。**無いことを黙って握り潰さない。**
    /// 帯（人の画面に流れる 1 行）。
    pub(crate) fn band(&self) -> &Band {
        &self.band
    }

    pub(crate) fn engine(&self) -> Result<&Arc<Engine>, ErrorData> {
        self.engine.as_ref().ok_or_else(|| {
            ErrorData::internal_error(
                "this sshboard build has no SSH engine attached".to_string(),
                None,
            )
        })
    }

    /// 接続一覧の置き場所を差し替える。**テストで OS の設定を汚さないため。**
    /// 画面を撮る口を差す（D26）。**Tauri を持っている側だけが差せる。**
    pub fn with_capture(mut self, capture: Arc<dyn crate::capture::WindowCapture>) -> Self {
        self.capture = Some(capture);
        self
    }

    /// 人の画面を動かす口を差す（D44）。**無ければ断るだけ。**
    pub fn with_view(mut self, view: Arc<dyn crate::view::ShowView>) -> Self {
        self.view = Some(view);
        self
    }

    /// 画面を動かす口。**無ければ、そう言う。**
    pub(crate) fn viewer(&self) -> Option<&Arc<dyn crate::view::ShowView>> {
        self.view.as_ref()
    }

    pub fn with_connections(mut self, path: PathBuf) -> Self {
        self.connections_path = Some(path);
        self
    }

    /// 一覧が変わったことを押し出す口を渡す。
    ///
    /// **これが無いと、AI が足した接続を人が知らないままになる**（PRD §4-2）。
    pub fn with_connections_watch(mut self, watch: Arc<ConnectionsWatch>) -> Self {
        self.connections_watch = Some(watch);
        self
    }

    /// 登録された接続の**識別子と名前だけ**を取り出す。
    ///
    /// **ここにホスト名を混ぜないこと**（CLAUDE.md 禁止事項 5）。
    /// 混ぜてよいかどうかは `ConnectionSummary` の側で守っている。
    pub fn connection_summaries(&self) -> Result<Vec<ConnectionSummary>, ErrorData> {
        let path = self.connections_file()?;

        Connections::load_or_empty(&path)
            .map(|connections| connections.summaries())
            .map_err(|error| {
                // 中身を載せない。**接続先が混ざりうる**（PRD §8）。
                ErrorData::internal_error(format!("cannot read connections: {error}"), None)
            })
    }

    /// 接続一覧のファイルの場所。
    fn connections_file(&self) -> Result<PathBuf, ErrorData> {
        match &self.connections_path {
            Some(path) => Ok(path.clone()),
            None => sshboard_connections::default_path().map_err(|error| {
                ErrorData::internal_error(format!("cannot locate connections: {error}"), None)
            }),
        }
    }

    /// 帯へ 1 行載せ、**画面が受け取るまで待つ。**
    ///
    /// 受け取りが返らないときはツールを失敗させる。見えないまま先へ進ませない。
    pub(crate) async fn show(&self, text: &str) -> Result<(), ErrorData> {
        let delivery = self.band.record(Actor::Ai, text);

        match delivery.wait_acked(self.ack_timeout).await {
            DeliveryOutcome::Delivered => Ok(()),
            // 接続先の情報を混ぜないこと（PRD §8）。ここに出せるのは件数だけ。
            DeliveryOutcome::TimedOut { acked, expected } => Err(ErrorData::internal_error(
                format!(
                    "sshboard did not confirm the operation on screen ({acked}/{expected} \
                     views acknowledged). Refusing to run unseen."
                ),
                None,
            )),
        }
    }
}

#[tool_router(router = tool_router)]
impl SshboardMcp {
    /// Phase 0 の疎通確認用。**サーバーへは繋がない。**
    #[tool(description = "Check that sshboard is reachable. Touches no remote server.")]
    pub async fn ping(&self) -> Result<String, ErrorData> {
        self.show("ping").await?;
        Ok("pong".to_string())
    }

    /// 追尾している出力の末尾を、**素のテキストで**返す。
    ///
    /// GUI には同じ出力が ANSI のまま流れている。**同じ 1 本を面ごとに違う形で出す**
    /// （Issue 005）。
    #[tool(
        description = "Read the plain-text tail of the output sshboard is following. Never contains ANSI escapes."
    )]
    pub async fn read_stream(&self) -> Result<String, ErrorData> {
        self.show("read_stream").await?;
        // **出力は接続ごと**（D60）。いまの宛先の面を返します。
        // 実行体が無い（ヘッドレス）ときだけ、繋ぐ前の口を返します。
        match self.engine.as_ref() {
            Some(engine) => Ok(engine.stream().await.plain_tail()),
            None => Ok(self.stream.plain_tail()),
        }
    }

    /// 接続を 1 件登録する。**ローカルの設定ファイルにだけ書きます。**
    ///
    /// **サーバーへは 1 バイトも書きません**（D2 / D21）。
    /// 秘密は受け取りません。パスフレーズは ssh-agent か OS ストアにあります（D11）。
    #[tool(
        description = "Register one connection in sshboard's local list. Writes only to the local config file - never to any remote server. Accepts no passwords or passphrases."
    )]
    pub async fn register_connection(
        &self,
        Parameters(request): Parameters<RegisterConnection>,
    ) -> Result<String, ErrorData> {
        // 弾くものは帯へ載せる前に弾く。**書けない要求で帯を埋めない。**
        check_id(&request.id)?;
        check_present("host", &request.host)?;
        check_present("user", &request.user)?;

        // **識別子だけを帯へ載せる。**帯は画面に出るので、
        // ホスト名を載せると画面の写真に接続先が写る（PRD §8）。
        self.show(&format!("register_connection {}", request.id))
            .await?;

        let path = self.connections_file()?;
        let held = Connections::load_or_empty(&path).map_err(|error| {
            ErrorData::internal_error(format!("cannot read connections: {error}"), None)
        })?;

        // **黙って上書きしない。**人が登録したものが消える。
        if held.get(&request.id).is_some() {
            return Err(ErrorData::invalid_params(
                format!("connection `{}` already exists", request.id),
                None,
            ));
        }

        let entry = ConnectionEntry {
            id: request.id.clone(),
            name: request.name,
            host: request.host,
            port: request.port,
            user: request.user,
            // 空文字は「指定なし」として扱う。ssh-agent を使う（D11）。
            key_path: request.key_path.filter(|path| !path.trim().is_empty()),
            keyring_passphrase_ref: None,
            // **AI にパスワードを預けさせない**（D11 / §14）。
            // 秘密を投入するのは人だけです。
            keyring_password_ref: None,
            fingerprint: None,
            known_hosts: None,
            color: request.color.filter(|value| !value.trim().is_empty()),
            tag: request.tag.filter(|value| !value.trim().is_empty()),
            // **AI が登録した接続では、AI は書けない**（D22）。
            // 自分で登録して自分に許可を出せるなら、囲いは意味を持たない。
            // 書き込み許可を出すのは、画面を見ている人だけ。
            write_roots: Vec::new(),
            // **AI が自分の権限を上げる道を、自分で開けない**（D48）。
            // `write_roots` と同じ理由です。決めるのは、画面を見ている人だけ。
            elevation: Elevation::None,
        };

        let next = Connections {
            version: held.version,
            connections: held
                .connections
                .into_iter()
                .chain(std::iter::once(entry))
                .collect(),
        };
        next.save(&path).map_err(|error| {
            ErrorData::internal_error(format!("cannot save connections: {error}"), None)
        })?;

        // **画面へ押し出す。**ファイルに入っただけでは、人は知らないまま。
        if let Some(watch) = &self.connections_watch {
            watch.notify();
        }

        Ok(format!("registered `{}`", request.id))
    }

    #[tool(
        description = "Change name, key path, tag or colour of a connection already in sshboard's local list. Never touches the pinned host key, the login user, the host or the port - those decide *which machine* this is, so they stay with the person at the screen. Accepts no passwords or passphrases."
    )]
    pub async fn update_connection(
        &self,
        Parameters(request): Parameters<UpdateConnection>,
    ) -> Result<String, ErrorData> {
        check_id(&request.id)?;
        self.show(&format!("update_connection {}", request.id))
            .await?;

        let path = self.connections_file()?;
        let held = Connections::load_or_empty(&path).map_err(|error| {
            ErrorData::internal_error(format!("cannot read connections: {error}"), None)
        })?;

        let Some(current) = held.get(&request.id).cloned() else {
            return Err(ErrorData::invalid_params(
                format!("connection `{}` does not exist", request.id),
                None,
            ));
        };

        // タグの長さと色の名前は、**保存する側（`sshboard-connections`）が見ます。**
        // ここで重ねると、片方だけ直したときに食い違います。

        // **触れないものは、触らない。**
        //
        // `fingerprint` は「この相手で間違いない」という記録です（D6）。
        // ここで消せる口を作ると、**AI が「更新」した瞬間にピン留めが黙って消えます。**
        // `host` / `user` / `port` はそもそも受け取りません —
        // **どの機械かを決める値**なので、画面を見ている人の手に残します（Issue #5）。
        let updated = ConnectionEntry {
            name: request.name.unwrap_or(current.name),
            // 空文字は「指定を外す」。ssh-agent へ戻ります。
            key_path: match request.key_path {
                Some(path) if path.trim().is_empty() => None,
                Some(path) => Some(path),
                None => current.key_path,
            },
            tag: match request.tag {
                Some(tag) if tag.trim().is_empty() => None,
                Some(tag) => Some(tag),
                None => current.tag,
            },
            color: match request.color {
                Some(color) if color.trim().is_empty() => None,
                Some(color) => Some(color),
                None => current.color,
            },
            ..current
        };

        let next = Connections {
            version: held.version,
            connections: held
                .connections
                .into_iter()
                .map(|entry| {
                    if entry.id == updated.id {
                        updated.clone()
                    } else {
                        entry
                    }
                })
                .collect(),
        };
        next.save(&path).map_err(|error| {
            ErrorData::internal_error(format!("cannot save connections: {error}"), None)
        })?;

        if let Some(watch) = &self.connections_watch {
            watch.notify();
        }

        Ok(format!("updated `{}`", request.id))
    }

    /// 既にある接続に**印（タグと色）だけ**を付ける。
    ///
    /// **ホストも利用者名も鍵も変えられません**（D21）。
    /// サーバーへは 1 バイトも書きません。
    #[tool(
        description = "Set the tag and colour mark on an existing connection. Changes only the mark - never the host, user, or key. Writes only to the local config file."
    )]
    pub async fn mark_connection(
        &self,
        Parameters(request): Parameters<MarkConnection>,
    ) -> Result<String, ErrorData> {
        check_id(&request.id)?;
        self.show(&format!("mark_connection {}", request.id))
            .await?;

        let path = self.connections_file()?;
        let held = Connections::load_or_empty(&path).map_err(|error| {
            ErrorData::internal_error(format!("cannot read connections: {error}"), None)
        })?;

        if held.get(&request.id).is_none() {
            return Err(ErrorData::invalid_params(
                format!("connection `{}` is not registered", request.id),
                None,
            ));
        }

        // **作り直して差し替える。**元の一覧を書き換えない。
        let marked: Vec<ConnectionEntry> = held
            .connections
            .into_iter()
            .map(|entry| {
                if entry.id != request.id {
                    return entry;
                }
                ConnectionEntry {
                    color: blank_to_none(request.color.clone()),
                    tag: blank_to_none(request.tag.clone()),
                    ..entry
                }
            })
            .collect();

        // 配色に無い色・長すぎるタグは、ここで save が弾く。
        Connections {
            version: held.version,
            connections: marked,
        }
        .save(&path)
        .map_err(|error| {
            ErrorData::invalid_params(format!("cannot save connections: {error}"), None)
        })?;

        if let Some(watch) = &self.connections_watch {
            watch.notify();
        }

        Ok(format!("marked `{}`", request.id))
    }

    /// 登録された接続の一覧。
    ///
    /// **識別子と名前だけを返します。**ホスト名・IP・利用者名・鍵のパス・
    /// 認証情報は 1 つも返しません（D11 / CLAUDE.md 禁止事項 5）。
    /// 画面を 1 枚撮る（D26）。**既定は伏せる。**
    ///
    /// 型検査は崩れを 1 件も止められなかった（1 日で 3 件出て、3 件とも人が見つけた）。
    /// **AI が自分で画面を見られないと、同じことが繰り返されます。**
    #[tool(
        description = "Photograph the sshboard window and return it as a PNG, so you can see \
                       what the app actually renders — a broken layout, a menu that fell back to \
                       English, text overflowing its box. Nothing here touches a remote server. \
                       \
                       By default the capture is redacted: connection names, tags, remote paths, \
                       fingerprints and file listings are painted over BEFORE the shot is taken, \
                       so an unredacted image is never produced. Sizes, positions, overlaps and \
                       overflow are all preserved, which is what you need to spot a broken layout. \
                       \
                       Ask for redact=false only when a human has told you to. The window belongs \
                       to the person sitting in front of it: describe what you see, and do not \
                       paste the image anywhere public. \
                       \
                       It fails when the sshboard window is not open, or when the operating system \
                       has not granted screen-recording permission. Neither is fixed by retrying — \
                       say so and ask a human."
    )]
    pub async fn capture_window(
        &self,
        Parameters(request): Parameters<CaptureWindow>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(capture) = self.capture.as_ref() else {
            return Err(ErrorData::internal_error(
                "画面がありません。sshboard のウィンドウが開いている必要があります".to_string(),
                None,
            ));
        };

        // **省略したら伏せる**（D26）。ここを `unwrap_or(false)` にした瞬間、
        // 引数を書き忘れた呼び出しが接続先を写します。
        let redact = request.redact.unwrap_or(true);
        let max_edge = request
            .max_edge
            .unwrap_or(DEFAULT_MAX_EDGE)
            .clamp(200, 4000);

        // **人の画面を撮ることも帯に出す**（PRD §4-2）。黙って撮らない。
        self.show(&format!(
            "capture_window（{}）",
            if redact {
                "伏せて撮る"
            } else {
                "伏せずに撮る"
            }
        ))
        .await?;

        let shot = capture
            .capture(redact, max_edge)
            .await
            .map_err(|why| ErrorData::internal_error(why, None))?;

        let told = format!(
            "{} / 実寸 {}x{} / 返した画像 {}x{} / {}",
            shot.title,
            shot.width,
            shot.height,
            shot.scaled_width,
            shot.scaled_height,
            if shot.redacted {
                "伏せて撮りました"
            } else {
                "**伏せずに撮りました**"
            }
        );
        let encoded = BASE64.encode(&shot.png);
        Ok(CallToolResult::success(vec![
            ContentBlock::text(told),
            ContentBlock::image(encoded, "image/png"),
        ]))
    }

    #[tool(
        description = "List the connections registered in sshboard. Returns identifiers and display names only - never hosts, users, or credentials."
    )]
    pub async fn list_connections(&self) -> Result<String, ErrorData> {
        self.show("list_connections").await?;

        let summaries = self.connection_summaries()?;
        serde_json::to_string(&summaries).map_err(|error| {
            ErrorData::internal_error(format!("cannot render connections: {error}"), None)
        })
    }
}

/// `capture_window` の引数。**どちらも省略できます。**
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct CaptureWindow {
    /// 伏せて撮るか。**省略したら伏せます**（D26）。
    ///
    /// 偽にしてよいのは、**人がそう言ったときだけ**です。
    pub redact: Option<bool>,
    /// 返す画像の長辺（画素）。**引き伸ばしはしません。**
    pub max_edge: Option<u32>,
}

/// `mark_connection` の引数。**印だけを変えます。**
///
/// ホストも利用者名も鍵も変えられません。**接続先を書き換える口にしない。**
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct MarkConnection {
    /// 印を付ける接続の識別子。
    pub id: String,
    /// タグ。`prod` / `本番` / `開発2` など。**12 文字まで。**空文字で外す。
    #[serde(default)]
    pub tag: Option<String>,
    /// 色。`red` `orange` `yellow` `green` `teal` `blue` `purple` `pink` のどれか。
    /// **16 進数は受け付けません。**空文字で外す。
    #[serde(default)]
    pub color: Option<String>,
}

/// 登録済みの接続を直す（Issue #5）。
///
/// **`register_connection` は衝突したら断ります。**それは正しい挙動で、
/// upsert にすると **AI が「更新」した瞬間にホスト鍵のピン留めが黙って消えます。**
/// 直す口を別に置き、**触れないものを型で示します。**
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct UpdateConnection {
    /// 直す接続の識別子。**これ自体は変えられません。**
    pub id: String,
    /// 人が読む名前。
    #[serde(default)]
    pub name: Option<String>,
    /// 秘密鍵のパス。空文字を渡すと**指定を外します**（ssh-agent へ戻す）。
    #[serde(default)]
    pub key_path: Option<String>,
    /// 印のタグ。**12 文字まで。**
    #[serde(default)]
    pub tag: Option<String>,
    /// 印の色。
    #[serde(default)]
    pub color: Option<String>,
}

/// `register_connection` の引数。
///
/// **秘密は受け取りません。**パスフレーズもパスワードも項目にありません。
/// 鍵は ssh-agent か、鍵ファイルのパスだけです（D11）。
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RegisterConnection {
    /// 機械が使う識別子。英数字と `.` `_` `-` のみ。
    pub id: String,
    /// 人が読む名前。
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub user: String,
    /// 秘密鍵のパス。
    ///
    /// 省略すると ssh-agent を使います。**ただし Windows では既定で使えません** —
    /// `ssh-agent` サービスがスタートアップ **Disabled** で出荷されるためです
    /// （Windows 11 Home 26200 で実測・Issue #4）。
    /// **Windows では、鍵のパスを指定してください。**
    /// パスワードで繋ぐ場合は、画面（GUI）から登録します
    /// — **AI に秘密は預けさせません**（D11 / §14）。
    #[serde(default)]
    pub key_path: Option<String>,
    /// 印のタグ。`prod` / `本番` / `開発2` など。**12 文字まで。**
    #[serde(default)]
    pub tag: Option<String>,
    /// 印の色。`red` `orange` `yellow` `green` `teal` `blue` `purple` `pink` のどれか。
    /// **16 進数は受け付けません**（配色側が明暗を選ぶため）。
    #[serde(default)]
    pub color: Option<String>,
}

fn default_ssh_port() -> u16 {
    22
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SshboardMcp {
    /// **人が答えたことを、こちらから知らせる**（Issue #29 の提案 1）。
    ///
    /// それまでは AI が `pending_status` を叩くしかなく、
    /// **ターンが終わったあとに押されると、知る手段がありません。**
    /// 毎回このやり取りになっていました ——
    ///
    /// ```text
    /// AI : console_open → 「人に尋ねています」
    /// 人 : 画面で答える
    /// AI : （気づかない。止まったまま）
    /// 人 : 「押したけど？」「気づけないの？」
    /// ```
    ///
    /// **`notifications/message` で押し出します。**MCP には
    /// 「待ちが解けた」専用の通知が無いので、記録の通知に乗せます。
    /// **拾うかはクライアント次第**ですが、Issue にこう書いてあります ——
    ///
    /// > クライアントが拾うかは別問題ですが、**送る側が持っていなければ始まりません。**
    ///
    /// **溜めません。**変わった瞬間に 1 通だけ。
    /// 同じ状態で繰り返し送ると、**人を疲れさせるのと同じことを AI にします。**
    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let Some(engine) = self.engine.clone() else {
            // 実行体が無い（ヘッドレスのテスト）。**知らせるものがありません。**
            return;
        };
        let peer = context.peer;
        let subscribed = Arc::clone(&self.subscribed);
        tokio::spawn(async move {
            let mut console = engine.subscribe_console_request();
            let mut passphrase = engine.subscribe_passphrase_request();
            let mut host_key = engine.subscribe_host_key_request();
            let mut operation = engine.subscribe_operation_request();
            // **いま尋ねているもの。**消えたもの ＝ 人が答えたもの（Issue #29・channels）。
            let mut before = crate::channel::Waiting::default();

            loop {
                // **どれか 1 つでも動いたら、まとめて今の形を送ります。**
                // 「何が解けたか」を当てさせず、**いまの待ちをそのまま**渡します ——
                // `pending_status` と同じものが届く方が、読む側は迷いません。
                tokio::select! {
                    changed = console.changed() => if changed.is_err() { break },
                    changed = passphrase.changed() => if changed.is_err() { break },
                    changed = host_key.changed() => if changed.is_err() { break },
                    changed = operation.changed() => if changed.is_err() { break },
                }

                // **人が答えたら、入力待ちの AI も起こす**（Claude Code の channels）。
                // 購読とは別です —— channels を付けずに立ち上げた側は黙って捨てます。
                let after = crate::channel::Waiting {
                    console: console.borrow().is_some(),
                    passphrase: passphrase.borrow().is_some(),
                    host_key: host_key.borrow().is_some(),
                    operation: operation.borrow().is_some(),
                };
                let gone = crate::channel::answered(before, after);
                before = after;
                if let Some(notice) = crate::channel::channel_notice(&gone) {
                    let pushed = ServerNotification::CustomNotification(CustomNotification::new(
                        crate::channel::CHANNEL_METHOD,
                        Some(notice),
                    ));
                    if peer.send_notification(pushed).await.is_err() {
                        break;
                    }
                }

                // **購読されていなければ送りません**（MCP の決まり）。
                // 送りつけると、要らないクライアントの口を埋めます。
                if !subscribed.lock().await.contains(PENDING_URI) {
                    continue;
                }
                if peer
                    .notify_resource_updated(ResourceUpdatedNotificationParam::new(PENDING_URI))
                    .await
                    .is_err()
                {
                    // **相手が居なくなった。**黙って止まります（繋ぎ直せば立て直ります）。
                    break;
                }
            }
        });
    }

    /// **待ちの状態を 1 つだけ置きます**（Issue #29）。
    ///
    /// 資源を増やしません —— **繋いだ全員の文脈を食う**ので、
    /// 置くのは「呼ばなくても要る」ものだけです（D49 と同じ考え）。
    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let about = Resource::new(PENDING_URI, "pending")
            .with_description(
                "What sshboard is waiting on the person for. **Subscribe to be told the moment \
                 they answer**, instead of polling pending_status. The contents are the same \
                 JSON pending_status returns.",
            )
            .with_mime_type("application/json");
        Ok(ListResourcesResult::with_all_items(vec![about]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri != PENDING_URI {
            return Err(ErrorData::resource_not_found(request.uri, None));
        }
        // **`pending_status` と同じものを返します。**2 つ作ると、
        // 片方だけ直る日が来ます（D39）。
        let said = self.pending_status().await?;
        Ok(ReadResourceResult::new(vec![ResourceContents::text(said, PENDING_URI)]).into())
    }

    /// **購読を覚えます**（Issue #29）。購読されていないものは push しません。
    ///
    /// `resources/unsubscribe` は rmcp で廃止扱いなので、実装しません ——
    /// **繋ぎが切れたら、送る先が消えて自然に止まります。**
    async fn subscribe(
        &self,
        request: SubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        self.subscribed.lock().await.insert(request.uri);
        Ok(())
    }

    fn get_info(&self) -> ServerConfig {
        // **呼ばなくても届く唯一の場所**（D49）。
        //
        // `about_sshboard` を作っても、**呼ばれなければ届きません。**
        // ここには**入口だけ**を置きます —— 全部書くと、
        // **繋いだ全員の文脈を毎回それだけ食います。**
        //
        // 選んだ 3 つは、**知らないと振る舞いが変わってしまうもの**です。
        //
        // 1. **人が同じ画面を見ている**（知らないと「誰も見ていない」前提で動く）
        // 2. **既定が空なのは故障ではない**（知らないと「壊れている」と報告する）
        // 3. **続きの読み方**
        // **待ちの解消を push すると名乗る**（Issue #29）。
        //
        // **記録の通知（`notifications/message`）は採りません** ——
        // SEP-2577 で廃止予定で、**消える口に乗せると、ある日黙って止まります。**
        // 代わりに**資源の更新**（`notifications/resources/updated`）を使います。
        // こちらは廃止されておらず、**AI が同じものを読める**という利点もあります。
        // **`claude/channel` を名乗る**（Issue #29）。名乗らないと、Claude Code は押し出しを受けません。
        let mut channel = std::collections::BTreeMap::new();
        channel.insert(
            crate::channel::CHANNEL_CAPABILITY.to_owned(),
            JsonObject::new(),
        );
        let mut info = ServerConfig::new(
            ServerCapabilities::builder()
                .enable_experimental_with(channel)
                .enable_tools()
                .enable_resources()
                .enable_resources_subscribe()
                .build(),
        );
        // **自分の名前を名乗る。**既定のままだと `rmcp`（ライブラリの名前）を
        // 名乗ってしまい、繋いだ AI からは**何のサーバーなのか分かりません。**
        info.server_info.name = "sshboard".into();
        info.server_info.version = env!("CARGO_PKG_VERSION").into();
        info.instructions = Some(INSTRUCTIONS.to_owned());
        info
    }
}

/// 空文字は「印なし」。**空文字をそのまま保存すると、空のタグが行に出る。**
fn blank_to_none(value: Option<String>) -> Option<String> {
    value.filter(|held| !held.trim().is_empty())
}

/// 識別子はファイルにも帯にも出る。**変な文字を通さない。**
fn check_id(id: &str) -> Result<(), ErrorData> {
    let usable = !id.trim().is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));

    if usable {
        Ok(())
    } else {
        Err(ErrorData::invalid_params(
            "id must be non-empty and use only A-Z a-z 0-9 . _ -".to_string(),
            None,
        ))
    }
}

fn check_present(field: &str, value: &str) -> Result<(), ErrorData> {
    if value.trim().is_empty() {
        Err(ErrorData::invalid_params(
            format!("{field} must not be empty"),
            None,
        ))
    } else {
        Ok(())
    }
}
