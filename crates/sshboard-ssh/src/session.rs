//! SSH 1 本。**この上に `sftp` と `exec` を載せます。**
//!
//! **2 本目を張りません**（PRD §4-1「裏で見えないセッションを張らない」）。
//! **すべての操作が帯に出ます**（PRD §4-2）。

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{keys, ChannelMsg};
use sshboard_band::{Actor, Band};
use sshboard_diag::{Diagnostics, Stage};

use crate::hostkey::{decide, fingerprint, fingerprints_for, SeenHostKey, Trust};
use crate::write_scope::{Refusal, WriteScope};

/// 何も流れない時間がこれを超えたら、**プロトコルの keepalive を送る**。
///
/// **ダミーのコマンドを打つ形にはしません。**それは帯に出る操作になり、
/// 「誰も打っていないコマンド」が並びます（PRD §4-2 / D25）。
/// SSH 自身の仕組みなら帯に出ず、**切れたときだけ**出ます。
///
/// 30 秒は、経路上の NAT / ロードバランサが黙った接続を切る値
/// （多くが 60〜120 秒）より十分短くとってあります。
const KEEPALIVE_EVERY: Duration = Duration::from_secs(30);

/// **繋ぎに行くのを諦めるまで**（実運用の指摘・2026-09-28）。
///
/// 実機からの報告 ——
///
/// > もう一度 MCP の connect を呼びました。**120 秒たっても返らず**、
/// > そのあとに呼んだ pending_status まで 120 秒以上返りません。
///
/// **MCP のサーバーは詰まっていません。**別の口から `pending_status` を呼ぶと
/// **0.0 秒で返ります**（実測）。詰まっているのは**呼んでいる側**で、
/// **1 本の呼びを待っている間、その席は次を送れません。**
///
/// つまり **`connect` が返らないこと自体**が本体でした。
/// ここには**時間切れが 1 つも設けられておらず**、OS の既定に委ねていました
/// （macOS で実測 **75 秒**、Windows は 120 秒前後）。
///
/// **`inactivity_timeout: None`（D25）とは別の話**です ——
/// あれは**繋がったあと切らない**ためのもので、正しい。
/// **繋ぎに行く時間を区切らない理由にはなりません。**
/// 前者を理由に後者を無くすと、**相手が居ない回に、人も AI も 2 分沈黙します。**
///
/// **20 秒。**遅い回線でも握手は通り、**人が「固まった」と思う前に返ります。**
const REACH_GIVE_UP_AFTER: Duration = Duration::from_secs(20);

/// 相手が**何も言ってこない**まま、これだけ経ったら諦める（Issue #31）。
///
/// **全体の締め切りではありません。**`run_operation` は正しく何十分もかかることがあり、
/// 一律に切ると**正しい仕事を途中で殺します。**切るのは「無音の長さ」です ——
/// 出力が 1 行でも来れば、そこから測り直します。
///
/// **`inactivity_timeout: None`（D25）とは別の話**です。あれは
/// **繋がったセッションを放っておいても切らない**ためで正しい。
/// **1 回のコマンドを無限に待つ理由にはなりません。**
const SILENT_GIVE_UP_AFTER: Duration = Duration::from_secs(120);

/// 返事が来ないまま何回まで送るか。**ここを超えたら切れたと判断する。**
///
/// 30 秒 × 4 = 2 分。**切れているのに繋がっているように見える時間**の上限です。
const KEEPALIVE_GIVE_UP_AFTER: usize = 4;

/// 繋げなかった理由。**握り潰さない。**
#[derive(Debug)]
pub enum SshError {
    /// **ホスト鍵が信用できない。**初見か、登録と食い違う。
    UntrustedHost {
        seen: SeenHostKey,
        trust: Trust,
    },
    Connect(String),
    Authenticate(String),
    Command(String),
    /// 帯が受け取りを返さなかった。**見えないまま実行しない**（D16）。
    NotShown(String),
    /// **AI の書き込みを囲いが断った**（D22）。サーバーへは届いていない。
    WriteRefused(Refusal),
    /// そのパスがサーバーに無い（2026-11-13）。**「読めない」とは別に返す**——人へ頼むことが違うため。
    NoSuchPath(String),
    /// そのパスを読む権限が無い（2026-11-13）。**「無い」とは別に返す。**
    PermissionDenied(String),
    /// **サーバーの OS が書き込みを断った**（2026-11-16）。sshboard の囲いではない。
    ///
    /// 「Permission denied」だけだと、人は sshboard の許可が足りないと受け取り、
    /// 書き込み先を広げる・版を上げる・繋ぎ直す、を繰り返しました（実運用の報告）。
    /// 直す所はサーバー上の持ち主と権限なので、**親の持ち主と権限を添えます。**
    ServerRefusedWrite {
        path: String,
        parent: String,
        /// 親の持ち主と権限（`uid 48・gid 48・権限 0755`）。読めなければ `None`。
        parent_facts: Option<String>,
    },
    /// 移す先が既に在る。**潰しません。**
    ///
    /// `Command` と分けたのは、人の画面が自分の言語で言えるようにするためです
    /// （AI が読む文は同じです）。
    AlreadyExists(String),
    /// ファイルを 1 つ扱う口に、ディレクトリが渡された。**文は `Command` の頃と同じです。**
    IsDirectory(String),
    /// 相手が黙ったままなので打ち切った。**文は `Command` の頃と同じです。**
    ///
    /// 分けたのは、人の画面が自分の言語で「返事が無かった」と言えるようにするためです。
    Silent {
        seconds: u64,
    },
}

impl std::fmt::Display for SshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SshError::UntrustedHost { seen, trust } => match trust {
                Trust::Mismatch { expected } => write!(
                    f,
                    "ホスト鍵が登録と違います（{} / 見えたもの {}・登録 {expected}）",
                    seen.algorithm, seen.fingerprint
                ),
                _ => write!(
                    f,
                    "初めて見るホストです（{} / {}）。確かめて登録してください",
                    seen.algorithm, seen.fingerprint
                ),
            },
            SshError::Connect(detail) => write!(f, "繋がりません: {detail}"),
            SshError::Authenticate(detail) => write!(f, "認証が通りません: {detail}"),
            SshError::Command(detail) => write!(f, "コマンドが通りません: {detail}"),
            SshError::NotShown(detail) => write!(f, "画面へ出せませんでした: {detail}"),
            SshError::WriteRefused(why) => write!(f, "書き込みを断りました: {why}"),
            SshError::NoSuchPath(path) => write!(f, "{path} はありません"),
            SshError::PermissionDenied(path) => write!(f, "{path} を読む権限がありません"),
            SshError::AlreadyExists(path) => write!(
                f,
                "コマンドが通りません: {path} は既に在ります。\
                 上書きしません（先に別の名前へ退避してください）"
            ),
            SshError::IsDirectory(path) => write!(
                f,
                "コマンドが通りません: {path} はディレクトリです。\
                 sshboard が AI に許すのはファイル 1 つずつです"
            ),
            SshError::Silent { seconds } => write!(
                f,
                "コマンドが通りません: {seconds} 秒のあいだ、相手から何も返ってきませんでした。打ち切りました"
            ),
            SshError::ServerRefusedWrite {
                path,
                parent,
                parent_facts,
            } => {
                write!(
                    f,
                    "{path}: Permission denied。sshboard の書き込み先の問題ではなく、\
                     サーバー上のファイル権限で断られました。sshboard の設定を変えても通りません。"
                )?;
                match parent_facts {
                    Some(facts) => write!(f, "親 {parent} は {facts} です。")?,
                    None => write!(f, "親 {parent} の持ち主と権限は読めませんでした。")?,
                }
                write!(
                    f,
                    "繋いでいるユーザーに、そこへ書く権限があるかをサーバー側で確かめてください"
                )
            }
        }
    }
}

impl std::error::Error for SshError {}

/// SFTP の断りを、**「無い」「読めない」「それ以外」に分ける**（2026-11-13）。
///
/// 文字で見分けず、サーバーが返した番号で見分けます（文言はサーバーごとに違う）。
pub(crate) fn sftp_failure(path: &str, error: russh_sftp::client::error::Error) -> SshError {
    use russh_sftp::protocol::StatusCode;
    match &error {
        russh_sftp::client::error::Error::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => SshError::NoSuchPath(path.to_owned()),
            StatusCode::PermissionDenied => SshError::PermissionDenied(path.to_owned()),
            _ => SshError::Command(error.to_string()),
        },
        _ => SshError::Command(error.to_string()),
    }
}

/// 囲いを、**リンクを解いたあとの場所で**見る（AI の書き込み・AI が操作へ渡すパス）。
///
/// - `refuse_link`: 宛先そのものがリンクなら断る（先が無いリンクも。辿ると外に物ができる）
/// - 許可ディレクトリも解いてから比べる（人が指した場所がリンクのことがある）
pub(crate) async fn real_verdict(
    sftp: &russh_sftp::client::SftpSession,
    scope: &WriteScope,
    path: &str,
    refuse_link: bool,
    as_dir: bool,
) -> Result<(), SshError> {
    if refuse_link {
        let is_link = sftp
            .symlink_metadata(path)
            .await
            .is_ok_and(|meta| meta.is_symlink());
        if is_link {
            return Err(SshError::WriteRefused(Refusal::Symlink));
        }
    }
    let real = real_path(sftp, path).await?;
    let mut real_roots = Vec::with_capacity(scope.roots().len());
    for root in scope.roots() {
        real_roots.push(real_path(sftp, root).await?);
    }
    WriteScope::permits_resolved(&real_roots, &real, as_dir).map_err(SshError::WriteRefused)
}

/// サーバーに解かせた本当の場所（`realpath`）。**まだ無い階層は、在る所まで遡って解き、
/// 残りを綴りのまま繋ぎます**（無い物はリンクではない）。
///
/// 「無い」以外の理由で解けないときは、**通さずに失敗させます**（見えない物を中と決めない）。
pub(crate) async fn real_path(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<String, SshError> {
    let mut current = path.to_string();
    let mut missing: Vec<String> = Vec::new();
    loop {
        match sftp.canonicalize(current.as_str()).await {
            Ok(real) => return Ok(rejoin(&real, &missing)),
            Err(error) => {
                let failure = sftp_failure(&current, error);
                if current == "/" || !matches!(failure, SshError::NoSuchPath(_)) {
                    return Err(failure);
                }
                let trimmed = current.trim_end_matches('/');
                let name = trimmed.rsplit('/').next().unwrap_or_default().to_string();
                if !name.is_empty() {
                    missing.push(name);
                }
                current = parent_of(&current);
            }
        }
    }
}

/// 解けた階層に、まだ無い階層（**深い順に積んだもの**）を繋ぎ直す。
fn rejoin(real: &str, missing_deepest_first: &[String]) -> String {
    let mut joined = real.trim_end_matches('/').to_string();
    for name in missing_deepest_first.iter().rev() {
        joined.push('/');
        joined.push_str(name);
    }
    if joined.is_empty() {
        joined.push('/');
    }
    joined
}

/// **ディレクトリなら断る。**リンクは辿らずにそれ自身を見ます（リンクを消すのはリンクだけ）。
async fn refuse_directory(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<(), SshError> {
    let meta = sftp
        .symlink_metadata(path)
        .await
        .map_err(|error| sftp_failure(path, error))?;
    if meta.is_dir() {
        return Err(SshError::IsDirectory(path.to_owned()));
    }
    Ok(())
}

/// 書けなかった理由を、**OS の拒否かそれ以外か**で分ける（2026-11-16）。
///
/// OS の拒否なら、親の持ち主と権限を読みに行って添えます（読めなくても断り方は変えない）。
pub(crate) async fn write_failure(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
    error: russh_sftp::client::error::Error,
) -> SshError {
    use russh_sftp::protocol::StatusCode;
    let denied = matches!(
        &error,
        russh_sftp::client::error::Error::Status(status)
            if status.status_code == StatusCode::PermissionDenied
    );
    if !denied {
        return SshError::Command(format!("{path}: {error}"));
    }
    let parent = parent_of(path);
    let parent_facts = sftp.metadata(&parent).await.ok().map(|meta| {
        let id = |value: Option<u32>| value.map_or_else(|| "?".to_string(), |v| v.to_string());
        let mode = meta
            .permissions
            .map_or_else(|| "?".to_string(), |bits| format!("{:04o}", bits & 0o7777));
        format!(
            "持ち主 uid {}・グループ gid {}・権限 {mode}",
            id(meta.uid),
            id(meta.gid)
        )
    });
    SshError::ServerRefusedWrite {
        path: path.to_owned(),
        parent,
        parent_facts,
    }
}

/// AI の書き込みの区切り（**テスト用の継ぎ目**が受け取る）。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStep {
    /// 囲いとリンクを確かめ終えた。**まだサーバーの物には触っていない。**
    Checked,
    /// 仮の名前へ書き終え、もう一度確かめた。**このあと本来の名前へ移す。**
    Staged,
}

/// [`SshSession::on_write_step`] に置くもの。
#[doc(hidden)]
pub type WriteStepHook = Arc<
    dyn Fn(WriteStep) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// 認証のやり方。**パスワード認証を用意しません**（履歴と記憶に残る経路を作らない）。
pub enum Auth {
    /// ssh-agent へ委譲する。**パスフレーズを製品が受け取らない**（D11・推奨）。
    Agent,
    /// 鍵ファイル。パスフレーズは**人がその場で入れたものを渡す**。
    Key {
        path: String,
        passphrase: Option<String>,
    },
    /// 利用者名とパスワード。
    ///
    /// **鍵より弱い。**それでも入れるのは、**この製品が置き換える相手
    /// （WinSCP / Tera Term）の利用者の多くがこれで繋いでいる**ためです（PRD §0-4）。
    /// 無ければ、狙っている層は 1 人も使えません。
    ///
    /// **製品はパスワードを持ちません。**人がその場で入れたものを渡すか、
    /// OS の資格情報ストアから引きます（D11）。
    Password { password: String },
}

/// 繋ぐときに要るもの。**接続先はここにしか無い。**
pub struct Target {
    /// 接続の識別子。**記録に出せる唯一の名前**（ホスト名は出せない・PRD §8）。
    pub id: Option<String>,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// 登録された指紋。**あればこちらを優先する。**
    pub pinned_fingerprint: Option<String>,
    /// `known_hosts` の中身。読めなければ空でよい。
    pub known_hosts: String,
    /// **AI が書いてよい範囲**（D22）。既定は `Denied` ＝ AI は書けない。
    pub write_scope: WriteScope,
}

/// ホスト鍵を見て覚えるだけのハンドラ。**判断は接続側が行う。**
struct Watcher {
    seen: Arc<Mutex<Option<SeenHostKey>>>,
}

impl client::Handler for Watcher {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        if let PublicKeyOrCertificate::PublicKey { key, .. } = server_public_key {
            let seen = SeenHostKey {
                algorithm: key.algorithm().to_string(),
                fingerprint: fingerprint(key.to_bytes().unwrap_or_default().as_slice()),
            };
            if let Ok(mut held) = self.seen.lock() {
                *held = Some(seen);
            }
        }
        // **ここでは通す。**判断は接続側で、記録した指紋と known_hosts に照らして行う。
        // 通したあとに信用できなければ、**セッションを捨てる。**
        Ok(true)
    }
}

/// 繋がっている 1 本。
pub struct SshSession {
    handle: Handle<Watcher>,
    band: Band,
    host_key: SeenHostKey,
    /// **AI が書いてよい範囲**（D22）。繋いだあとでも差し替えられます ——
    /// `connections.toml` で足した・外した場所が、繋ぎ直さずに効くように。
    /// 写しのままにすると、**外したはずの場所に AI が書けたまま**になります。
    write_scope: RwLock<WriteScope>,
    /// AI の書き込みの区切りで呼ぶもの（**テスト用の継ぎ目**。普段は空）。
    write_step_hook: Mutex<Option<WriteStepHook>>,
}

impl SshSession {
    /// **下の SSH が切れているか**（2026-11-12）。相手か網が切ると真になります。
    ///
    /// 切れているのに「開いている」と表に残すと、端末は `Channel send error`、
    /// 繋ぎ直しは「すでに繋がっています」で行き止まりになりました。
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// 繋いで、ホスト鍵を確かめる。
    ///
    /// **信用できないホストとは、繋いだあとでもセッションを捨てます。**
    pub async fn connect(
        target: &Target,
        auth: &Auth,
        band: Band,
        diag: &Diagnostics,
    ) -> Result<Self, SshError> {
        let id = target.id.as_deref();
        diag.info(
            Stage::Reach,
            id,
            format!("繋ぎに行きます（ポート {}）", target.port),
        );

        let seen = Arc::new(Mutex::new(None));
        let config = Arc::new(client::Config {
            // **黙っていても切らせない**（D25）。タブに開いたまま置く道具なので、
            // 席を外している間に切れていると、戻ったときに全部やり直しになる。
            inactivity_timeout: None,
            keepalive_interval: Some(KEEPALIVE_EVERY),
            keepalive_max: KEEPALIVE_GIVE_UP_AFTER,
            ..Default::default()
        });

        // **区切る**（実運用の指摘・2026-09-28）。区切らないと OS の既定まで待ち、
        // **その間、呼んだ席は次の呼びを送れません。**
        let reaching = client::connect(
            config,
            (target.host.as_str(), target.port),
            Watcher {
                seen: Arc::clone(&seen),
            },
        );
        let mut handle = match tokio::time::timeout(REACH_GIVE_UP_AFTER, reaching).await {
            Err(_) => {
                // **「時間切れ」と「繋がらない」を分ける**（この製品で何度も踏んだ形）。
                // 前者は**相手が黙っている**、後者は**相手が断っている**。
                // 同じ字にすると、人は違うほうを直しにかかります。
                diag.error(
                    Stage::Reach,
                    id,
                    format!(
                        "{} 秒待っても返事がありません（ポート {}）",
                        REACH_GIVE_UP_AFTER.as_secs(),
                        target.port
                    ),
                    "相手が動いているか、経路（VPN・許可 IP・ファイアウォール）を確かめてください。                     **断られたのではなく、黙っています。**",
                );
                return Err(SshError::Connect(format!(
                    "{} 秒待っても返事がありません",
                    REACH_GIVE_UP_AFTER.as_secs()
                )));
            }
            Ok(result) => result.map_err(|error| {
                diag.error(
                    Stage::Reach,
                    id,
                    format!("繋がりません: {error}"),
                    "相手が動いているか、ポート番号と経路（VPN・許可 IP）を確かめてください",
                );
                SshError::Connect(error.to_string())
            })?,
        };
        diag.info(Stage::Reach, id, "繋がりました");

        let host_key = seen
            .lock()
            .ok()
            .and_then(|held| held.clone())
            .ok_or_else(|| SshError::Connect("ホスト鍵を受け取れませんでした".into()))?;

        let known = fingerprints_for(&target.known_hosts, &target.host, target.port);
        let trust = decide(&host_key, target.pinned_fingerprint.as_deref(), &known);

        if !trust.is_acceptable() {
            let (what, hint) = match &trust {
                Trust::Mismatch { .. } => (
                    "ホスト鍵が登録と違います",
                    "サーバーを建て直したのでなければ、すり替えの疑いがあります。\
                     建て直したと分かっているなら、接続の登録から指紋を消してください",
                ),
                _ => (
                    "初めて見るホストです",
                    "画面に出た指紋を確かめて登録してください（サーバー上の \
                     `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` と見比べます）",
                ),
            };
            diag.error(
                Stage::HostKey,
                id,
                format!(
                    "{what}（{} / {}）",
                    host_key.algorithm, host_key.fingerprint
                ),
                hint,
            );

            // **繋いだあとでも捨てる。**信用できないまま使わない。
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "", "")
                .await;
            return Err(SshError::UntrustedHost {
                seen: host_key,
                trust,
            });
        }

        diag.info(
            Stage::HostKey,
            id,
            format!(
                "ホスト鍵を確かめました（{} / {}）",
                host_key.algorithm, host_key.fingerprint
            ),
        );

        authenticate(&mut handle, &target.user, auth, diag, id).await?;
        diag.info(Stage::Auth, id, "認証が通りました");

        Ok(Self {
            handle,
            band,
            host_key,
            write_scope: RwLock::new(target.write_scope.clone()),
            write_step_hook: Mutex::new(None),
        })
    }

    /// 繋がっている相手のホスト鍵。**人が known_hosts と突き合わせるため。**
    pub fn host_key(&self) -> &SeenHostKey {
        &self.host_key
    }

    /// この接続で AI が書いてよい範囲（いまの値の写し）。**人へ見せるため。**
    ///
    /// 錠が壊れていたら**書けない側**を返します（囲いを広げる側に倒さない）。
    pub fn write_scope(&self) -> WriteScope {
        self.write_scope
            .read()
            .map(|scope| scope.clone())
            .unwrap_or_default()
    }

    /// AI が書いてよい範囲を差し替える。**繋ぎ直さずに効きます。**
    pub fn set_write_scope(&self, scope: WriteScope) {
        match self.write_scope.write() {
            Ok(mut held) => *held = scope,
            // 壊れた錠の中身は信用しない。新しい値で上書きして戻す。
            Err(poisoned) => {
                *poisoned.into_inner() = scope;
                self.write_scope.clear_poison();
            }
        }
    }

    /// コマンドを実行し、**出た物すべてと終了コード**を返す。**先に帯へ出す**（D16）。
    ///
    /// **stderr も終了コードも捨てません**（product-baseline §8）。
    /// 捨てていた頃は、入っていないコマンドを打つと**空の成功**に見えました
    /// （テスト用サーバーに `uptime` が無く、実際にそう見えた・2026-08-30）。
    pub async fn exec(&self, actor: Actor, command: &str) -> Result<Ran, SshError> {
        self.exec_with_stdin(actor, command, None).await
    }

    /// 無音の上限を指定して打つ（Issue #31）。
    ///
    /// **長くかかってよい仕事**は、呼ぶ側が広げられます。既定は [`SILENT_GIVE_UP_AFTER`]。
    pub async fn exec_capped(
        &self,
        actor: Actor,
        command: &str,
        stdin: Option<&str>,
        silent_cap: Duration,
    ) -> Result<Ran, SshError> {
        self.exec_inner(actor, command, stdin, silent_cap).await
    }

    /// 同じものを、**標準入力を渡して**打つ（D48 / Issue #19）。
    ///
    /// `sudo -S` へパスワードを渡す道はここしかありません ——
    /// **コマンド行へ置くと `ps` で他人に見えます。**
    ///
    /// **`stdin` は帯へ出しません。**帯は画面に出るので、出したら
    /// **パスワードが画面と巻き戻しの両方に残ります。**
    /// 帯へ出るのは `$ {command}` だけで、これは今までと同じです。
    ///
    /// 渡し終えたら **`eof` を送ります。**送らないと `cat` のように
    /// 入力の終わりを待つものが**返ってきません**（実際に返らなくなる）。
    pub async fn exec_with_stdin(
        &self,
        actor: Actor,
        command: &str,
        stdin: Option<&str>,
    ) -> Result<Ran, SshError> {
        self.exec_inner(actor, command, stdin, SILENT_GIVE_UP_AFTER)
            .await
    }

    async fn exec_inner(
        &self,
        actor: Actor,
        command: &str,
        stdin: Option<&str>,
        silent_cap: Duration,
    ) -> Result<Ran, SshError> {
        self.show(actor, &format!("$ {command}")).await?;

        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;

        if let Some(fed) = stdin {
            channel
                .data(fed.as_bytes())
                .await
                // **中身をエラーに載せません。**載せると記録へ流れます。
                .map_err(|_| SshError::Command("標準入力を渡せませんでした".into()))?;
            channel
                .eof()
                .await
                .map_err(|_| SshError::Command("標準入力を閉じられませんでした".into()))?;
        }

        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut status = None;
        // **無音が続いたら諦める。**1 行でも来たら、そこから測り直します。
        loop {
            let message = match tokio::time::timeout(silent_cap, channel.wait()).await {
                Ok(Some(message)) => message,
                // 相手が口を閉じた。**正常な終わり。**
                Ok(None) => break,
                Err(_) => {
                    let _ = channel.close().await;
                    return Err(SshError::Silent {
                        seconds: silent_cap.as_secs(),
                    });
                }
            };
            match message {
                ChannelMsg::Data { ref data } => out.extend_from_slice(data),
                // **ここを落としていた。**stderr は別の流れで来る。
                ChannelMsg::ExtendedData { ref data, .. } => err.extend_from_slice(data),
                ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
                // **`Eof` で抜けない。**終了コードはそのあとに来る
                // （Data… → Eof → ExitStatus → Close）。抜けると `status` が
                // いつも `None` になり、**成功と失敗を見分けられない**（実際になった）。
                ChannelMsg::Eof => {}
                ChannelMsg::Close => break,
                _ => {}
            }
        }

        Ok(Ran {
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
            status,
        })
    }

    /// 帯へ載せ、画面が受け取るまで待つ（D16）。
    pub(crate) async fn show(&self, actor: Actor, text: &str) -> Result<(), SshError> {
        let delivery = self.band.record(actor, text);
        match delivery.wait_acked(Duration::from_secs(2)).await {
            sshboard_band::DeliveryOutcome::Delivered => Ok(()),
            sshboard_band::DeliveryOutcome::TimedOut { acked, expected } => {
                Err(SshError::NotShown(format!("{acked}/{expected}")))
            }
        }
    }
}

async fn authenticate(
    handle: &mut Handle<Watcher>,
    user: &str,
    auth: &Auth,
    diag: &Diagnostics,
    id: Option<&str>,
) -> Result<(), SshError> {
    let result = match auth {
        // **agent へ委譲する道は OS ごとに違う**（D11）。分岐は下の関数に閉じている。
        Auth::Agent => {
            diag.info(Stage::Auth, id, "ssh-agent の鍵で試します");
            return authenticate_with_agent(handle, user, diag, id).await;
        }
        Auth::Password { password } => {
            diag.info(Stage::Auth, id, "パスワードで試します");
            handle
                .authenticate_password(user, password)
                .await
                .map_err(|error| SshError::Authenticate(error.to_string()))?
        }
        Auth::Key { path, passphrase } => {
            let key = load_secret_key(path, passphrase.as_deref())
                .map_err(|error| SshError::Authenticate(format!("鍵を読めません: {error}")))?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|error| {
                    // **鍵の種類を聞けなかった。**ここも記録に残します（Issue #33）。
                    diag.error(
                        Stage::Auth,
                        id,
                        format!("相手が受け付ける鍵の形を聞けませんでした（{error}）"),
                        "繋ぎ直してください。続くなら相手の sshd の設定を確かめてください",
                    );
                    SshError::Authenticate(error.to_string())
                })?
                .flatten();
            handle
                .authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
                .map_err(|error| {
                    diag.error(
                        Stage::Auth,
                        id,
                        format!("鍵で認証を試せませんでした（{error}）"),
                        "鍵が読めていても、相手が受け付けない形のことがあります。\
                         `diagnostics` の 1 つ前の行に、読めた形が出ています",
                    );
                    SshError::Authenticate(error.to_string())
                })?
        }
    };

    if result.success() {
        // **ここでは書きません。**通ったことは呼んだ側（`connect`）が 1 回だけ書きます ——
        // 両方で書くと同じ時刻に 2 行並び、「2 回認証した」と読まれました（2026-10-26）。
        return Ok(());
    }

    // **何で試したかを言う。**「受け付けられません」だけでは、
    // 鍵を直すのかパスワードを直すのか分かりません。
    let (why, next) = match auth {
        Auth::Password { .. } => (
            "パスワードが受け付けられませんでした".to_string(),
            "利用者名とパスワードを確かめてください。\
             サーバーが `PasswordAuthentication no` のこともあります",
        ),
        _ => (
            "鍵が受け付けられませんでした".to_string(),
            "その鍵の公開鍵が、相手の `~/.ssh/authorized_keys` に入っているか確かめてください。\
             パスフレーズ付きの鍵なら、入れたパスフレーズが正しいかも確かめてください",
        ),
    };
    // **認証で落ちたことを残す**（Issue #33）。
    //
    // ここには `diag` の行が 1 本もありませんでした。**ホスト鍵の行で記録が途切れ**、
    // 実運用でこう報告されました ——
    //
    // > 失敗した段階が `diagnostics` に残らない（最後の行は host-key の info）
    //
    // **追えない失敗は、直せない失敗**です（Issue #10 の教訓）。
    // **打ったものは 1 バイトも残しません**（D14）。残すのは「認証で落ちた」事実だけ。
    diag.error(
        Stage::Auth,
        id,
        format!("認証が失敗しました（{why}）"),
        next,
    );
    Err(SshError::Authenticate(format!("{why}。{next}")))
}

/// agent へ繋げないときに出す案内。
///
/// **`ssh-add -l` を打たせて終わりにしない**（Issue #4）。
/// Windows で打つと `No such file or directory` としか出ず、
/// **サービスが無効であることには辿り着けません。**そこで人は止まります。
#[cfg(unix)]
const AGENT_HINT: &str = "ssh-agent が動いていないか、SSH_AUTH_SOCK が渡っていません。\
     端末で `ssh-add -l` が通るか確かめてください。\
     通らないなら、接続の設定で**鍵のパスを直接指定**してください";

/// Windows 向け。**素の Windows 11 では ssh-agent は動いていません。**
///
/// `ssh-agent` サービスがスタートアップ Disabled で出荷され、
/// `ssh-add.exe` は同梱されているのに繋ぐ先がない、という状態が既定です
/// （Windows 11 Home 26200 で実測・Issue #4）。
#[cfg(windows)]
const AGENT_HINT: &str = "**Windows では ssh-agent が既定で無効です。**\
     `ssh-agent` サービスがスタートアップ Disabled で出荷されるためで、\
     `ssh-add -l` は `No such file or directory` としか返しません。\
     **接続の設定で鍵のパスを直接指定する**のが早い解決です。\
     agent を使いたいなら、管理者権限の PowerShell で\
     `Set-Service ssh-agent -StartupType Automatic; Start-Service ssh-agent` \
     のあと `ssh-add <鍵>` を実行してください";

/// ssh-agent へ委譲して認証する。**製品は鍵にもパスフレーズにも触りません**（D11）。
///
/// **agent への繋ぎ方は OS で違います。**
/// Unix は `SSH_AUTH_SOCK`。Windows は OpenSSH の名前付きパイプで、
/// それが無ければ Pageant（PuTTY）を試します。
/// **Pageant を見るのは実利です**（D19）。この層の利用者は鍵を `.ppk` で持っていて、
/// Pageant に入っていればそのまま繋がります。
#[cfg(unix)]
async fn authenticate_with_agent(
    handle: &mut Handle<Watcher>,
    user: &str,
    diag: &Diagnostics,
    id: Option<&str>,
) -> Result<(), SshError> {
    let mut agent = keys::agent::client::AgentClient::connect_env()
        .await
        .map_err(|error| {
            diag.error(
                Stage::Auth,
                id,
                format!("ssh-agent に繋げません: {error}"),
                AGENT_HINT,
            );
            SshError::Authenticate(format!("ssh-agent: {error}"))
        })?;
    try_agent_identities(handle, user, &mut agent, diag, id).await
}

#[cfg(windows)]
async fn authenticate_with_agent(
    handle: &mut Handle<Watcher>,
    user: &str,
    diag: &Diagnostics,
    id: Option<&str>,
) -> Result<(), SshError> {
    /// Windows の OpenSSH agent が待っている場所。**固定の名前。**
    const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

    // 1. Windows の OpenSSH agent
    let openssh_error =
        match keys::agent::client::AgentClient::connect_named_pipe(OPENSSH_PIPE).await {
            Ok(mut agent) => return try_agent_identities(handle, user, &mut agent, diag, id).await,
            Err(error) => error,
        };

    // 2. Pageant（PuTTY）。**`.ppk` を持っている人がここに居る**（D19）。
    match keys::agent::client::AgentClient::connect_pageant().await {
        Ok(mut agent) => try_agent_identities(handle, user, &mut agent, diag, id).await,
        // **どちらが駄目だったかを両方出す。**片方だけだと人が探せない。
        Err(pageant_error) => {
            diag.error(
                Stage::Auth,
                id,
                format!(
                    "ssh-agent に繋げません（OpenSSH: {openssh_error} / Pageant: {pageant_error}）"
                ),
                AGENT_HINT,
            );
            Err(SshError::Authenticate(format!(
                "ssh-agent に繋げません（OpenSSH: {openssh_error} / Pageant: {pageant_error}）"
            )))
        }
    }
}

/// agent が持っている鍵を順に試す。**通ったら、そこで終わり。**
///
/// **どの鍵を試したかを指紋で記録します。**指紋は秘密ではありません。
/// **コメントは記録しません** — パスやメールアドレスが入っているためです。
async fn try_agent_identities<S>(
    handle: &mut Handle<Watcher>,
    user: &str,
    agent: &mut keys::agent::client::AgentClient<S>,
    diag: &Diagnostics,
    id: Option<&str>,
) -> Result<(), SshError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let identities = agent.request_identities().await.map_err(|error| {
        diag.error(
            Stage::Auth,
            id,
            format!("ssh-agent から鍵の一覧を取れません: {error}"),
            // **ここが Issue #4 で実際に出た所。**`early eof` は
            // 「繋がったが相手が居ない」形で返ってきます。
            AGENT_HINT,
        );
        SshError::Authenticate(format!("ssh-agent: {error}"))
    })?;

    // **1 本も入っていないのと、入っているが合わないのは別**です。
    // 前者は「鍵を足す」、後者は「別の鍵を使う」。次の一手が違います。
    if identities.is_empty() {
        diag.error(
            Stage::Auth,
            id,
            "ssh-agent に鍵が 1 本も入っていません".to_string(),
            AGENT_HINT,
        );
        return Err(SshError::Authenticate(
            "ssh-agent に鍵が 1 本も入っていません".into(),
        ));
    }

    let mut tried = Vec::new();
    for identity in identities {
        let keys::agent::AgentIdentity::PublicKey { key, .. } = identity else {
            continue;
        };
        let shown = key.fingerprint(Default::default()).to_string();
        tried.push(shown.clone());

        let attempt = handle
            .authenticate_publickey_with(user, key, None, agent)
            .await
            .map_err(|error| {
                diag.error(
                    Stage::Auth,
                    id,
                    format!("鍵を出せません（{shown}）: {error}"),
                    "接続が途中で切れた可能性があります。もう一度試してください",
                );
                SshError::Authenticate(error.to_string())
            })?;

        if attempt.success() {
            diag.info(Stage::Auth, id, format!("鍵が通りました（{shown}）"));
            return Ok(());
        }
        diag.info(Stage::Auth, id, format!("受け付けられません（{shown}）"));
    }

    // **「鍵が無い」と「全部弾かれた」を混ぜない。**人が次にやることが違う。
    if tried.is_empty() {
        diag.error(
            Stage::Auth,
            id,
            "ssh-agent に鍵が 1 本も入っていません",
            "`ssh-add <鍵のパス>` で入れるか、接続の登録に鍵のパスを書いてください",
        );
        return Err(SshError::Authenticate(
            "ssh-agent に鍵がありません（ssh-add してください）".into(),
        ));
    }

    diag.error(
        Stage::Auth,
        id,
        format!(
            "ssh-agent の鍵 {} 本とも受け付けられませんでした（{}）",
            tried.len(),
            tried.join(" / ")
        ),
        "この相手に対応する鍵が ssh-agent に入っていません。\
         `ssh-add <鍵のパス>` で足すか、接続の登録に鍵のパスを書いてください",
    );
    Err(SshError::Authenticate(format!(
        "ssh-agent の鍵 {} 本とも受け付けられませんでした。\
         この相手に対応する鍵が入っていない可能性が高いです",
        tried.len()
    )))
}

/// コマンドを 1 回打った結果。
///
/// **成功と失敗を見分けられる形で返す。**`String` だけを返していた頃は、
/// 入っていないコマンドが「空の成功」に見えました。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// 標準出力。
    pub out: String,
    /// 標準エラー。**空とは限らないし、空でも失敗しているとは限らない。**
    pub err: String,
    /// 終了コード。**返してこないサーバーもある**ので `Option`。
    pub status: Option<u32>,
}

impl Ran {
    /// 終了コードが 0 か。**返ってこなかったときは判断しない。**
    pub fn succeeded(&self) -> bool {
        self.status == Some(0)
    }
}

/// 開いている対話コンソール 1 本（D29）。
///
/// **打鍵はここを通ります。**帯へは載せません — 1 キーずつ載せると帯が溢れ、
/// 受け取り待ち（D16）を挟むと端末が使い物になりません。
/// **開始と終了は帯に出ます**ので、「誰がいつ握ったか」は残ります。
///
/// 出力は `OutputStream` へ流れます。**GUI も MCP も同じ 1 本を見ます**（PRD §4-1）。
pub struct Console {
    write: russh::ChannelWriteHalf<russh::client::Msg>,
}

impl Console {
    /// 打ち込む。**中身を解釈しません。**バイト列のままシェルへ渡します。
    pub async fn type_in(&self, bytes: &[u8]) -> Result<(), SshError> {
        self.write
            .data_bytes(bytes.to_vec())
            .await
            .map_err(|error| SshError::Command(error.to_string()))
    }

    /// 窓の大きさを伝える。**伝えないと `vi` や `top` が崩れます。**
    pub async fn resize(&self, cols: u32, rows: u32) -> Result<(), SshError> {
        self.write
            .window_change(cols, rows, 0, 0)
            .await
            .map_err(|error| SshError::Command(error.to_string()))
    }

    /// 止める（D29 の停止）。**失敗させません。**
    ///
    /// 止まらない停止ボタンは、無い方がましです。切断と同じ扱いにします。
    pub async fn close(&self) {
        let _ = self.write.eof().await;
        let _ = self.write.close().await;
    }
}

/// `sftp` で見えたもの 1 件。**中身は持ちません。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// 1 件の属性（`stat`）。
///
/// **持つのはサーバー上のパスと属性だけ**で、ホスト名も利用者名も入りません
/// （PRD §8）。`uid` / `gid` は数値で、**名前は引きません**
/// （引くには別のコマンドが要り、それは `stat` の仕事ではない）。
/// **この crate は serde に依存しません。**JSON にするのは MCP 側の仕事です
/// （`DirEntry` も同じ扱い）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// 8 進数 4 桁（`0644`）。**返してこないサーバーもある**ので `Option`。
    pub permissions: Option<String>,
    /// 最終更新（UNIX 秒）。**返してこないサーバーもある。**
    pub modified: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
}

impl SshSession {
    /// 同じセッションの上に `sftp` を開く。**2 本目の接続を張りません。**
    pub(crate) async fn sftp(&self) -> Result<russh_sftp::client::SftpSession, SshError> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .map_err(|error| SshError::Command(error.to_string()))
    }

    /// ディレクトリの一覧。**先に帯へ出す**（D16）。
    pub async fn list_dir(&self, actor: Actor, path: &str) -> Result<Vec<DirEntry>, SshError> {
        self.show(actor, &format!("ls {path}")).await?;

        let sftp = self.sftp().await?;
        let entries = sftp
            .read_dir(path)
            .await
            .map_err(|error| sftp_failure(path, error))?;

        Ok(entries
            .map(|entry| DirEntry {
                name: entry.file_name(),
                is_dir: entry.file_type().is_dir(),
                size: entry.metadata().size.unwrap_or(0),
            })
            .collect())
    }

    /// 1 件の属性を見る。**シンボリックリンクは辿った先**を返します。
    ///
    /// `list_dir` は名前と大きさしか返しません。**権限と更新日時は、
    /// 「なぜ読めないのか」を人にも AI にも説明できる唯一の材料**です。
    pub async fn stat(&self, actor: Actor, path: &str) -> Result<FileFacts, SshError> {
        self.show(actor, &format!("stat {path}")).await?;

        let sftp = self.sftp().await?;
        let metadata = sftp
            .metadata(path)
            .await
            // **どのパスの話かを必ず添える。**「駄目でした」で終わらせない。
            .map_err(|error| SshError::Command(format!("{path} を見られません: {error}")))?;

        Ok(FileFacts {
            path: path.to_string(),
            is_dir: metadata.is_dir(),
            size: metadata.size.unwrap_or(0),
            // **8 進数の 4 桁で返す。**`33188` を見せられても人は読めない。
            // 種別のビットは落として、権限だけを残す。
            permissions: metadata
                .permissions
                .map(|bits| format!("{:04o}", bits & 0o7777)),
            modified: metadata.mtime,
            uid: metadata.uid,
            gid: metadata.gid,
        })
    }

    /// ファイルを丸ごと読む。**バイト列のまま返します。**
    ///
    /// **ここで文字コードを決めません。**EUC-JP のログが実在するので
    /// （Issue 002・手元のテスト用サーバーでも再現済み）、
    /// **変換するかどうかは呼び出し側が決めます。**
    pub async fn read_file(&self, actor: Actor, path: &str) -> Result<Vec<u8>, SshError> {
        self.read_up_to(actor, path, None).await
    }

    /// 上限つきで読む。**`limit` より 1 バイトだけ多く読んだ所でやめます。**
    ///
    /// 丸ごと読んでから大きさを見ると、`/dev/zero` や巨大なログでメモリを使い切ります。
    /// 返りが `limit` より長ければ、**ファイルは上限を超えています**（中身は途中まで）。
    /// 断り方を決めるのは呼ぶ側です。
    pub async fn read_file_capped(
        &self,
        actor: Actor,
        path: &str,
        limit: u64,
    ) -> Result<Vec<u8>, SshError> {
        self.read_up_to(actor, path, Some(limit)).await
    }

    async fn read_up_to(
        &self,
        actor: Actor,
        path: &str,
        limit: Option<u64>,
    ) -> Result<Vec<u8>, SshError> {
        use tokio::io::AsyncReadExt;

        self.show(actor, &format!("read {path}")).await?;

        let sftp = self.sftp().await?;
        let file = sftp
            .open(path)
            .await
            .map_err(|e| SshError::Command(e.to_string()))?;
        let mut bytes = Vec::new();
        // 上限が無ければ最後まで（人が手元へ落とすとき）。
        let at_most = limit.map_or(u64::MAX, |limit| limit.saturating_add(1));
        file.take(at_most)
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        Ok(bytes)
    }

    /// **書き込みの入口はここ 1 か所**（D22）。
    ///
    /// 囲いがかかるのは **AI だけ**です。人は普通の SFTP クライアントとして自由に使えます
    /// （PRD §3「人（GUI）の側は制限しない」）。
    fn allow_write(&self, actor: Actor, path: &str, as_dir: bool) -> Result<(), SshError> {
        if actor == Actor::Human {
            return Ok(());
        }
        let scope = self.write_scope();
        let verdict = if as_dir {
            scope.permits_dir(path)
        } else {
            scope.permits(path)
        };
        verdict.map_err(SshError::WriteRefused)
    }

    /// **AI の書き込みを、シンボリックリンクを解いたあとの場所でもう一度見る。**
    ///
    /// [`Self::allow_write`] は綴りしか見ません。囲いの中にリンクが 1 本在ると、
    /// 綴りは中のまま、書き込みは外へ届きます。人は縛りません。
    async fn allow_real_write(
        &self,
        sftp: &russh_sftp::client::SftpSession,
        actor: Actor,
        path: &str,
        as_dir: bool,
    ) -> Result<(), SshError> {
        if actor == Actor::Human {
            return Ok(());
        }
        // ファイルは、宛先そのものがリンクなら断る。ディレクトリは解いた先で見る
        // （人が指した書き込み先そのものが、リンクのことがある）。
        real_verdict(sftp, &self.write_scope(), path, !as_dir, as_dir).await
    }

    /// AI の書き込みの区切りで、継ぎ目に置かれたものを呼ぶ。**人の書き込みでは呼びません。**
    pub(crate) async fn reached(&self, actor: Actor, step: WriteStep) {
        if actor == Actor::Human {
            return;
        }
        let hook = self
            .write_step_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            hook(step).await;
        }
    }

    /// **テスト用の継ぎ目。**確かめてから書くまでのあいだに、サーバーの上で物が
    /// 入れ替わる場面を再現するために在ります。製品の中からは呼びません。
    #[doc(hidden)]
    pub fn on_write_step(&self, hook: WriteStepHook) {
        *self
            .write_step_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
    }

    /// AI が操作へ渡すパス（`{file}`）を、**リンクを解いたあとの場所で**見る。
    ///
    /// 綴りが書き込み先の下でも、リンクなら、走るのは囲いの外に在る別の物です。
    pub async fn confirm_inside_write_scope(&self, path: &str) -> Result<(), SshError> {
        let sftp = self.sftp().await?;
        real_verdict(&sftp, &self.write_scope(), path, true, true).await
    }

    /// ディレクトリを（親ごと）用意する。**既に在るものは触りません。**
    ///
    /// AI のときは、囲いの中に入る階層だけを作ります。囲いの外の階層は
    /// **既に在る前提**で飛ばし、無ければ下の階層の作成が正直に失敗します。
    pub async fn ensure_dir(&self, actor: Actor, path: &str) -> Result<(), SshError> {
        self.allow_write(actor, path, true)?;
        self.show(actor, &format!("mkdir -p {path}")).await?;

        let sftp = self.sftp().await?;
        self.allow_real_write(&sftp, actor, path, true).await?;
        self.reached(actor, WriteStep::Checked).await;
        let mut made: Vec<String> = Vec::new();
        for dir in ancestors(path) {
            if self.allow_write(actor, &dir, true).is_err() {
                // 囲いの外の階層。**作らないが、断りもしない**（既に在るはずのもの）。
                continue;
            }
            match sftp.metadata(&dir).await {
                Ok(meta) if meta.is_dir() => continue,
                Ok(_) => {
                    return Err(SshError::Command(format!(
                        "{dir} は既にファイルとして在ります"
                    )))
                }
                Err(_) => {
                    if let Err(error) = sftp.create_dir(&dir).await {
                        // 見てから作るまでのあいだに、ほかの誰かが作ることがある（SFTP は
                        // `Failure` としか返さない）。**在ってほしい場所が在れば成功**。
                        // 自分が作ったものではないので、`made` には入れない（片付けで消さない）。
                        if matches!(sftp.metadata(&dir).await, Ok(meta) if meta.is_dir()) {
                            continue;
                        }
                        return Err(write_failure(&sftp, &dir, error).await);
                    }
                    made.push(dir);
                }
            }
        }
        if made.is_empty() {
            return Ok(());
        }
        // 確かめてから作るまでのあいだに、途中の階層がリンクへ差し替わることがある。
        // **作った物がどこにできたかを見直し、外なら、いま作った分だけ片付けて断ります**
        // （空のディレクトリなので、消して失うものは無い）。
        if let Err(refusal) = self.allow_real_write(&sftp, actor, path, true).await {
            for dir in made.iter().rev() {
                // 片付けられなくても、返すのは元の断り（空のディレクトリが残るだけ）。
                let _ = sftp.remove_dir(dir.as_str()).await;
            }
            return Err(refusal);
        }
        Ok(())
    }

    /// ファイルを 1 つ上げる。**書く前に帯へ出します**（D16）。
    ///
    /// 中身は**バイト列のまま**渡します。ここで文字コードを決めません。
    pub async fn upload(&self, actor: Actor, path: &str, bytes: &[u8]) -> Result<u64, SshError> {
        use tokio::io::AsyncWriteExt;

        // **サーバーへ触る前に断る。**断ったのに 0 バイトのファイルが残る、を起こさない。
        self.allow_write(actor, path, false)?;
        self.show(actor, &format!("upload {path} ({} bytes)", bytes.len()))
            .await?;

        let sftp = self.sftp().await?;
        self.allow_real_write(&sftp, actor, path, false).await?;
        self.reached(actor, WriteStep::Checked).await;
        if actor != Actor::Human {
            // AI は、宛先の名前を開かずに置く（確かめたあとに差し込まれたリンクを辿らない）。
            return self.upload_fenced(&sftp, path, bytes).await;
        }
        let mut file = match sftp.create(path).await {
            Ok(file) => file,
            Err(error) => return Err(write_failure(&sftp, path, error).await),
        };
        file.write_all(bytes)
            .await
            .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
        file.shutdown()
            .await
            .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
        Ok(bytes.len() as u64)
    }

    /// ファイルを 1 つ、別の名前へ移す（Issue #27）。**移動元も移動先も囲いの中だけ。**
    ///
    /// 片方だけを見ると、囲いの外へ運び出す道（あるいは外から持ち込む道）になります。
    /// **既にある宛先は潰しません** —— 退避のつもりで本物を消す形を作らない。
    pub async fn rename_file(&self, actor: Actor, from: &str, to: &str) -> Result<(), SshError> {
        self.allow_write(actor, from, false)?;
        self.allow_write(actor, to, false)?;
        self.show(actor, &format!("mv {from} {to}")).await?;

        let sftp = self.sftp().await?;
        self.allow_real_write(&sftp, actor, from, false).await?;
        self.allow_real_write(&sftp, actor, to, false).await?;
        self.reached(actor, WriteStep::Checked).await;
        refuse_directory(&sftp, from).await?;
        if sftp.symlink_metadata(to).await.is_ok() {
            return Err(SshError::AlreadyExists(to.to_owned()));
        }
        match sftp.rename(from, to).await {
            Ok(()) => Ok(()),
            Err(error) => Err(write_failure(&sftp, to, error).await),
        }
    }

    /// ファイルを 1 つ消す（Issue #27）。**囲いの中だけ・ディレクトリは消さない。**
    ///
    /// 再帰削除は、間違えたときに失うものの幅が違います。
    pub async fn remove_file(&self, actor: Actor, path: &str) -> Result<(), SshError> {
        self.allow_write(actor, path, false)?;
        self.show(actor, &format!("rm {path}")).await?;

        let sftp = self.sftp().await?;
        self.allow_real_write(&sftp, actor, path, false).await?;
        self.reached(actor, WriteStep::Checked).await;
        refuse_directory(&sftp, path).await?;
        match sftp.remove_file(path).await {
            Ok(()) => Ok(()),
            Err(error) => Err(write_failure(&sftp, path, error).await),
        }
    }

    /// ファイルの権限を変える（Phase 2・2026-12-08）。**人の画面だけ。**
    ///
    /// AI には渡しません —— 囲いの中でも断ります。囲いは「どこへ書くか」の線で、
    /// 実行できるようにする・誰でも読めるようにする、の線ではありません。
    /// **8 進数 4 桁（`0o7777`）まで。**ファイルの種別のビットは書き換えません。
    pub async fn set_permissions(
        &self,
        actor: Actor,
        path: &str,
        mode: u32,
    ) -> Result<(), SshError> {
        if actor != Actor::Human {
            return Err(SshError::WriteRefused(Refusal::PersonOnly));
        }
        if mode > 0o7777 {
            return Err(SshError::Command(format!(
                "権限は 8 進数 4 桁までです（{mode:o} は範囲外）"
            )));
        }
        self.show(actor, &format!("chmod {mode:04o} {path}"))
            .await?;

        let sftp = self.sftp().await?;
        let attributes = russh_sftp::protocol::FileAttributes {
            permissions: Some(mode),
            ..Default::default()
        };
        match sftp.set_metadata(path, attributes).await {
            Ok(()) => Ok(()),
            Err(error) => Err(write_failure(&sftp, path, error).await),
        }
    }

    /// 対話コンソールを 1 本開く（D29）。**PTY を要求し、シェルを起こします。**
    ///
    /// 出力は `into` へ流れ、**GUI へは生・MCP へは素**で配られます（Issue 005）。
    /// 人が止めたら（`OutputStream::stop`）、そこで読むのをやめます。
    pub async fn open_console(
        &self,
        actor: Actor,
        cols: u32,
        rows: u32,
        into: Vec<Arc<sshboard_stream::OutputStream>>,
        // **シェルが自分で終わったとき**（`exit` でログアウトした など）に 1 回だけ呼ぶ。
        // こちらが止めたとき（流し先が止まった）は呼びません（2026-10-26）。
        on_end: Option<Box<dyn FnOnce() + Send + 'static>>,
    ) -> Result<Console, SshError> {
        // **握ったことは帯に出す**（D29）。打鍵は出さないが、開始は出す。
        self.show(actor, "console opened").await?;

        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;

        // `xterm-256color` は xterm.js が解釈できる並びを出させるため（D7）。
        channel
            .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        channel
            .request_shell(true)
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;

        let (mut read, write) = channel.split();

        // 読む側は回しっぱなしにする。**stderr も同じ流れへ入れる**
        // （端末では区別せずに見えるのが正しい）。
        //
        // **流し先が複数あります**（D60）—— この端末だけの出力と、
        // 画面が見ている接続ごとの出力。
        // **同じチャネルを 2 回読むのではありません**（PRD §4-1）。
        // 1 回読んだものを両方へ配るだけです。
        tokio::spawn(async move {
            let mut stopped_by_us = false;
            while let Some(message) = read.wait().await {
                let chunk = match message {
                    ChannelMsg::Data { ref data } => data.to_vec(),
                    ChannelMsg::ExtendedData { ref data, .. } => data.to_vec(),
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => continue,
                };
                // 人が止めたら、そこで終わり（PRD §4-3）。
                // **1 つでも止まっていたら止めます** —— 止める相手を選ばせると、
                // 「［止める］を押したのに流れ続ける面がある」が起きます。
                if into.iter().any(|out| out.push(&chunk).is_err()) {
                    stopped_by_us = true;
                    break;
                }
            }
            // **シェルが終わったことを知らせる。**知らせないと、終わった端末が
            // 一覧にも画面にも残り続けました（「ログアウト」のまま・2026-10-26）。
            if !stopped_by_us {
                if let Some(on_end) = on_end {
                    on_end();
                }
            }
        });

        Ok(Console { write })
    }

    /// ログを追う。**同じ 1 本の出力を、GUI へは生・MCP へは素で流します**（Issue 005）。
    ///
    /// 人が止めたら（`OutputStream::stop`）、**その場で追うのをやめます**（PRD §4-3）。
    pub async fn follow(
        &self,
        actor: Actor,
        path: &str,
        lines: u32,
        into: Arc<sshboard_stream::OutputStream>,
    ) -> Result<(), SshError> {
        // 引数を組み立てるのは**こちら**で、外から任意の文字列を渡させない（D3）。
        let command = format!("tail -n {lines} -f {}", shell_quote(path));
        self.show(actor, &format!("$ {command}")).await?;

        let mut channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;
        channel
            .exec(true, command)
            .await
            .map_err(|error| SshError::Command(error.to_string()))?;

        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { ref data } => {
                    // 人が止めたら、そこで終わり（PRD §4-3）。
                    if into.push(data).is_err() {
                        break;
                    }
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }

        let _ = channel.close().await;
        Ok(())
    }
}

/// パスを 1 語として渡す。**`run_command` を作らないための下ごしらえ**（D3）。
///
/// 単引用符で囲み、中の単引用符だけを閉じ直す。
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// `/a/b/c` を `["/", "/a", "/a/b", "/a/b/c"]` へ。**浅い順。**
/// 1 つ上の階層。**`/` の親は `/`。**
pub(crate) fn parent_of(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(at) => trimmed[..at].to_string(),
    }
}

fn ancestors(path: &str) -> Vec<String> {
    let mut out = vec!["/".to_string()];
    let mut current = String::new();
    for component in path.split('/').filter(|c| !c.is_empty()) {
        current.push('/');
        current.push_str(component);
        out.push(current.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ancestors, parent_of, rejoin, SshError};

    /// **種類を分けても、AI が読む文は 1 文字も変えない。**
    ///
    /// 「既に在る」「ディレクトリ」を種類として持つのは、人の画面が自分の言語の文を
    /// 引けるようにするためです。AI へ返る文（この表示）は今までどおりです。
    #[test]
    fn the_split_out_refusals_keep_the_wording_the_ai_reads() {
        assert_eq!(
            SshError::AlreadyExists("/srv/app/b.conf".to_string()).to_string(),
            "コマンドが通りません: /srv/app/b.conf は既に在ります。\
             上書きしません（先に別の名前へ退避してください）"
        );
        assert_eq!(
            SshError::IsDirectory("/srv/app".to_string()).to_string(),
            "コマンドが通りません: /srv/app はディレクトリです。\
             sshboard が AI に許すのはファイル 1 つずつです"
        );
    }

    #[test]
    fn missing_levels_are_put_back_under_the_resolved_ancestor_in_order() {
        let missing = vec!["app.yml".to_string(), "conf".to_string()];
        assert_eq!(
            rejoin("/srv/releases/42", &missing),
            "/srv/releases/42/conf/app.yml"
        );
        assert_eq!(rejoin("/", &missing), "/conf/app.yml");
        assert_eq!(rejoin("/srv/app", &[]), "/srv/app");
        assert_eq!(rejoin("/", &[]), "/");
    }

    #[test]
    fn the_parent_is_one_level_up_and_the_root_is_its_own_parent() {
        assert_eq!(parent_of("/opt/app/img"), "/opt/app");
        assert_eq!(parent_of("/opt/app/img/"), "/opt/app");
        assert_eq!(parent_of("/opt"), "/");
        assert_eq!(parent_of("/"), "/");
    }

    #[test]
    fn ancestors_are_listed_from_the_root_downwards() {
        assert_eq!(
            ancestors("/srv/app/release"),
            vec!["/", "/srv", "/srv/app", "/srv/app/release"]
        );
    }

    #[test]
    fn a_trailing_or_doubled_slash_does_not_produce_an_empty_level() {
        // 空の階層が 1 つ混じると `mkdir ""` を投げて、読みにくい失敗になる。
        assert_eq!(ancestors("/srv//app/"), vec!["/", "/srv", "/srv/app"]);
        assert_eq!(ancestors("/"), vec!["/"]);
    }
}
