//! 画面からサーバーを触る口。**MCP と同じ [`Engine`] を通ります**（PRD §4-1）。
//!
//! ここは**人の操作**なので、書き込みの囲い（D22）はかかりません。
//! 囲いは AI の口にだけかかります（PRD §3「人（GUI）の側は制限しない」）。

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use sshboard_band::Actor;
use sshboard_diag::Event;
use sshboard_engine::{
    Engine, OnConflict, Opened, OperationAsk as EngineOperationAsk, OperationProposal,
};
use tauri::{AppHandle, Emitter, State};

use crate::screen_failure::ScreenFailure;

/// 開いている接続が変わったことを画面へ配るイベント。
pub const SESSION_EVENT: &str = "session://changed";

/// 画面へ配る「いまのセッション」。
///
/// **開いている一覧だけでは足りません**（2026-09-18 に実機で踏みました）。
/// AI が `focus_connection` で宛先を動かしても、**開いている顔ぶれは変わらない**ので、
/// 一覧だけを流すと画面からは「何も変わっていない」に見えます。
///
/// 実測 ——
///
/// ```text
/// MCP  : operationsGoTo = web-01
/// 画面 : Batch が選ばれたまま
/// ```
///
/// **この製品の根拠は「人がいつでも、どのサーバーを触っているか見えていること」**
/// です（PRD §4-1）。**宛先は、一覧と同じ 1 通で運びます。**
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub open: Vec<Opened>,
    pub active: Option<String>,
}

/// 画面へ返すディレクトリの 1 件。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// **AI がここへ書けるか**（UI 案・2026-10-21）。
    ///
    /// 行ごとに「書ける / 読むだけ」を出すため。**判定は Rust 側の
    /// `WriteScope` が唯一の出どころ**で、画面側で同じ規則を書き直しません ——
    /// ずれると**嘘の安心**になります（D22 / D39）。
    ///
    /// **既定は空＝全部 `false`。**何も印が付かないのが普通の状態です。
    pub ai_writable: bool,
}

/// 開いている接続の変化を画面へ押し出す。
///
/// **AI が繋いだり切ったりしたときに、人が知らないままにならないため**（PRD §4-2）。
pub fn spawn_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe();
        while watching.changed().await.is_ok() {
            // **開いているもの全部**を流す（D25）。タブに 1 本残らず出すため。
            let open: Vec<Opened> = watching.borrow().clone();
            // **宛先も一緒に。**別便にすると、片方だけ届いた瞬間がずれになります。
            let active = engine.active().await.map(|held| held.id);
            if let Err(error) = app.emit(SESSION_EVENT, SessionState { open, active }) {
                eprintln!("[sshboard] 接続の変化を画面へ渡せません: {error}");
            }
        }
    });
}

/// 繋げなかった理由。**文字列に潰さない。**
///
/// 画面が「この指紋で登録しますか」「パスフレーズを入れてください」を出せないと、
/// 人はそこで行き止まりになる（**実際になった**）。
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConnectFailure {
    /// 初見のホスト。**人が確かめて登録すれば繋がる。**
    Untrusted {
        algorithm: String,
        fingerprint: String,
        /// 登録済みの指紋。**あるのに食い違うなら、すり替えの疑い。**
        expected: Option<String>,
    },
    /// 鍵にパスフレーズが要る。
    PassphraseNeeded,
    /// それ以外。
    ///
    /// **画面は `failure` の符丁から、表示の言語の文を組みます。**
    /// `message` はエンジンの文そのもの（日本語）で、符丁を知らない画面のために残しています。
    Other {
        message: String,
        /// 箱に入れているのは、失敗の側を小さく保つためです（成功のときにも同じだけ運ぶので）。
        failure: Box<ScreenFailure>,
    },
}

impl From<sshboard_engine::EngineError> for ConnectFailure {
    fn from(error: sshboard_engine::EngineError) -> Self {
        use sshboard_engine::EngineError;
        match error {
            EngineError::UntrustedHost {
                algorithm,
                fingerprint,
                expected,
                ..
            } => ConnectFailure::Untrusted {
                algorithm,
                fingerprint,
                expected,
            },
            EngineError::PassphraseNeeded { .. } => ConnectFailure::PassphraseNeeded,
            other => ConnectFailure::Other {
                message: other.to_string(),
                failure: Box::new(ScreenFailure::from(other)),
            },
        }
    }
}

/// 繋ぐ。`passphrase` は**人がその場で入れたもの**だけ（D14）。
#[tauri::command]
pub async fn session_connect(
    id: String,
    passphrase: Option<String>,
    engine: State<'_, Arc<Engine>>,
) -> Result<Opened, ConnectFailure> {
    // 空文字は「入れていない」。空のまま鍵へ渡すと、読めない理由が分かりにくくなる。
    let passphrase = passphrase.filter(|value| !value.is_empty());
    engine
        .connect(Actor::Human, &id, passphrase)
        .await
        .map_err(ConnectFailure::from)
}

/// 切る。`id` を省略すると、いまの宛先。
#[tauri::command]
pub async fn session_disconnect(
    id: Option<String>,
    engine: State<'_, Arc<Engine>>,
) -> Result<Option<Opened>, String> {
    Ok(engine.disconnect(Actor::Human, id.as_deref()).await)
}

/// 開いているもの全部と、いまの宛先。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatus {
    /// **1 本残らず**（D25）。タブに出すのはこれ。
    pub open: Vec<Opened>,
    /// 操作がどれへ行くか。
    pub active: Option<String>,
}

#[tauri::command]
pub async fn session_status(engine: State<'_, Arc<Engine>>) -> Result<SessionStatus, String> {
    Ok(SessionStatus {
        open: engine.open_connections().await,
        active: engine.active().await.map(|open| open.id),
    })
}

/// 操作の宛先を変える。**タブを押したとき。**
#[tauri::command]
pub async fn session_focus(
    id: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<Opened, ScreenFailure> {
    engine.focus(&id).await.map_err(ScreenFailure::from)
}

/// # 人のファイル操作は、接続を名指しする
///
/// ここから下の `remote_*` は、どれも `connection`（一覧を読んだ接続の識別子）を受け取り、
/// `Engine::on` の中で動かします。**画面の宛先（`held.active`）には頼りません。**
///
/// 宛先は AI も動かせます（`focus_connection`）。パスだけを受け取っていた頃は、
/// 人が 1 台目で［削除］を押す直前に宛先が動くと、**同じパスが 2 台目で消えました**
/// （人の操作なので、書き込みの囲いも掛からない）。
#[tauri::command]
pub async fn remote_list_dir(
    connection: String,
    path: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<Vec<Listed>, ScreenFailure> {
    engine
        .on(&connection, list_dir_marked(&engine, &path))
        .await
}

async fn list_dir_marked(engine: &Engine, path: &str) -> Result<Vec<Listed>, ScreenFailure> {
    let entries = engine
        .list_dir(Actor::Human, path)
        .await
        .map_err(ScreenFailure::from)?;

    // **印は 1 件ずつ Rust に聞く。**`WriteScope` の規則を画面側へ写さないため。
    let mut listed: Vec<Listed> = Vec::with_capacity(entries.len());
    for entry in entries {
        let full = join_remote(path, &entry.name);
        let writable = engine.ai_may_write(&full, entry.is_dir).await;
        listed.push(Listed {
            name: entry.name,
            is_dir: entry.is_dir,
            size: entry.size,
            ai_writable: writable,
        });
    }

    // ディレクトリを先に、あとは名前順。**並びが毎回変わると人が見失う。**
    listed.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(listed)
}

/// 画面へ出すために読む量の上限（AI の `read_file` と同じ 8 MiB）。
const MAX_SHOWN_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    pub bytes: u64,
    /// UTF-8 として読めないバイトがあったか。**画面に出す。**
    pub was_lossy: bool,
    pub text: String,
}

/// ファイルを読む。**文字コードはここで決めます**（画面に出すため）。
///
/// UTF-8 でない中身が実在するので（EUC-JP のログ・Issue 002）、
/// **読めなかったことを黙らず、画面へ伝えます。**
#[tauri::command]
pub async fn remote_read_file(
    connection: String,
    path: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<ReadResult, ScreenFailure> {
    // **上限で読むのをやめる。**画面に出すための口で、丸ごと読むと
    // 終わらないファイルや巨大なログで画面ごと固まる。手元へ落とす側には上限を付けない。
    let bytes = engine
        .on(
            &connection,
            engine.read_file_capped(Actor::Human, &path, MAX_SHOWN_BYTES),
        )
        .await
        .map_err(ScreenFailure::from)?;
    if bytes.len() as u64 > MAX_SHOWN_BYTES {
        return Err(ScreenFailure::too_large(path, MAX_SHOWN_BYTES));
    }

    let text = String::from_utf8_lossy(&bytes);
    Ok(ReadResult {
        bytes: bytes.len() as u64,
        was_lossy: matches!(text, std::borrow::Cow::Owned(_)),
        text: text.into_owned(),
    })
}

#[tauri::command]
pub async fn remote_ensure_dir(
    connection: String,
    path: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .on(&connection, engine.ensure_dir(Actor::Human, &path))
        .await
        .map_err(ScreenFailure::from)
}

/// 人の画面から、サーバーのファイル 1 つの名前を変える（Phase 2）。
/// **人は囲いで縛らない**が、宛先が在れば潰さず、ディレクトリは動かさない（エンジン側）。
#[tauri::command]
pub async fn remote_file_rename(
    connection: String,
    from: String,
    to: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .on(&connection, engine.rename_file(Actor::Human, &from, &to))
        .await
        .map_err(ScreenFailure::from)
}

/// 人の画面から、サーバーのファイル 1 つを消す（Phase 2）。
/// **確かめるのは画面**（もう一度押してから呼ぶ）。ディレクトリは消さない。
#[tauri::command]
pub async fn remote_file_remove(
    connection: String,
    path: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .on(&connection, engine.remove_file(Actor::Human, &path))
        .await
        .map_err(ScreenFailure::from)
}

/// 画面で打たれた権限（`644` / `0750`）を読む。**8 進数 3〜4 桁だけ。**
fn parse_mode(typed: &str) -> Result<u32, ScreenFailure> {
    let typed = typed.trim();
    let shaped = (3..=4).contains(&typed.len()) && typed.chars().all(|c| ('0'..='7').contains(&c));
    if !shaped {
        return Err(ScreenFailure::bad_mode(typed));
    }
    u32::from_str_radix(typed, 8).map_err(|_| ScreenFailure::bad_mode(typed))
}

/// いまの権限（`0644`）。サーバーが返さなければ `None`。
#[tauri::command]
pub async fn remote_file_mode(
    connection: String,
    path: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<Option<String>, ScreenFailure> {
    engine
        .on(&connection, engine.stat(Actor::Human, &path))
        .await
        .map(|facts| facts.permissions)
        .map_err(ScreenFailure::from)
}

/// 人の画面から、ファイルの権限を変える（Phase 2）。**AI には無い口。**
#[tauri::command]
pub async fn remote_file_chmod(
    connection: String,
    path: String,
    mode: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    let mode = parse_mode(&mode)?;
    engine
        .on(
            &connection,
            engine.set_permissions(Actor::Human, &path, mode),
        )
        .await
        .map_err(ScreenFailure::from)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Uploaded {
    pub name: String,
    pub remote: String,
    pub bytes: u64,
}

/// 手元のファイルを上げる。**1 件ずつ帯に出ます。**
#[tauri::command]
pub async fn remote_upload(
    connection: String,
    local_paths: Vec<String>,
    remote_dir: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<Vec<Uploaded>, ScreenFailure> {
    let mut done = Vec::with_capacity(local_paths.len());
    for local in local_paths {
        let path = PathBuf::from(&local);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| ScreenFailure::no_file_name(&local))?;
        let remote = join_remote(&remote_dir, &name);

        // **1 件失敗したら、そこで止める。**残りを黙って続けると、
        // どこまで上がったのかが分からなくなる。
        let bytes = engine
            .on(
                &connection,
                engine.upload_file(Actor::Human, &path, &remote),
            )
            .await
            .map_err(|error| {
                ScreenFailure::from(error)
                    .reading_local(path.to_string_lossy())
                    .for_item(&name)
            })?;
        done.push(Uploaded {
            name,
            remote,
            bytes,
        });
    }
    Ok(done)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Downloaded {
    pub name: String,
    pub local: String,
    pub bytes: u64,
}

/// サーバーのファイルを手元へ落とす。**1 件ずつ帯に出ます。**
///
/// `overwrite` が真になるのは、**人が画面で「上書きする」を選んだとき**だけです。
/// 既定では、同じ名前が手元にあれば断ります（product-baseline §13）。
#[tauri::command]
pub async fn remote_download(
    connection: String,
    names: Vec<String>,
    remote_dir: String,
    local_dir: String,
    overwrite: bool,
    engine: State<'_, Arc<Engine>>,
) -> Result<Vec<Downloaded>, ScreenFailure> {
    let local_dir = PathBuf::from(&local_dir);
    if !local_dir.is_dir() {
        return Err(ScreenFailure::local_dir_missing(
            local_dir.to_string_lossy(),
        ));
    }
    let on_conflict = if overwrite {
        OnConflict::Overwrite
    } else {
        OnConflict::Refuse
    };

    let mut done = Vec::with_capacity(names.len());
    for requested in &names {
        let name = safe_local_name(requested)?;
        let local = local_dir.join(name);

        // **名前の検査だけに頼らない。**Windows の `C:x`（ドライブ相対）のように、
        // 区切り文字が無いのに階層が変わる書き方がある。
        // 実際に繋いだ結果が、人が選んだディレクトリの直下かどうかで見る。
        if local.parent() != Some(local_dir.as_path()) {
            return Err(ScreenFailure::unsafe_name(name));
        }
        // **同じ名前が手元に在れば、サーバーへ行く前に断る。**エンジンも同じ所で断りますが、
        // あちらの理由は文で届くので、画面が自分の言語で言えるように先に見ます。
        if !overwrite && local.exists() {
            return Err(ScreenFailure::local_exists(name));
        }

        // **1 件失敗したら、そこで止める**（上げる側と同じ）。
        // 残りを黙って続けると、どこまで落ちたのかが分からなくなる。
        let bytes = engine
            .on(
                &connection,
                engine.download_file(
                    Actor::Human,
                    &join_remote(&remote_dir, name),
                    &local,
                    on_conflict,
                ),
            )
            .await
            .map_err(|error| {
                ScreenFailure::from(error)
                    .writing_local(local.to_string_lossy())
                    .for_item(name)
            })?;
        done.push(Downloaded {
            name: name.to_owned(),
            local: local.to_string_lossy().into_owned(),
            bytes,
        });
    }
    Ok(done)
}

/// サーバーから来た名前を、**落とし先の 1 階層分の名前として**受け取る。
///
/// **一覧を返すのはサーバー**です。`../` を含む名前を返されたまま繋ぐと、
/// **繋いだ相手が手元の好きな場所へ書ける**ことになります。
/// ここは「1 語であること」だけを通します（許可リストの考え方・D3 と同じ）。
fn safe_local_name(name: &str) -> Result<&str, ScreenFailure> {
    let ok = !name.trim().is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0');

    if ok {
        Ok(name)
    } else {
        Err(ScreenFailure::unsafe_name(name))
    }
}

/// 手元のディレクトリ 1 つ分。
///
/// **左右で同じ形にする。**片方だけ違う形だと、画面で並べたときに揃わない。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalListing {
    pub path: String,
    /// 1 つ上。**根まで来たら `None`**（上へ行き過ぎない）。
    pub parent: Option<String>,
    pub entries: Vec<Listed>,
}

/// 手元のディレクトリを読む。**中身は読みません**（名前・種別・大きさだけ）。
///
/// `path` を省略すると持ち主の home から始めます。
#[tauri::command]
pub async fn local_list_dir(path: Option<String>) -> Result<LocalListing, ScreenFailure> {
    let here = match path.filter(|value| !value.trim().is_empty()) {
        Some(value) => PathBuf::from(value),
        None => home_dir().ok_or_else(ScreenFailure::no_home)?,
    };

    let mut entries = Vec::new();
    let reading = std::fs::read_dir(&here).map_err(|error| {
        // **握り潰さない。**読めない理由（権限・存在しない）が分からないと動けない。
        ScreenFailure::local_unreadable(here.to_string_lossy(), error.to_string())
    })?;

    for entry in reading.flatten() {
        let Ok(meta) = entry.metadata() else {
            // 1 件読めなくても一覧全体を諦めない。**壊れた symlink で全部消えない。**
            continue;
        };
        entries.push(Listed {
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: meta.is_dir(),
            size: meta.len(),
            // **手元の PC。**柵（D22）はサーバー側だけの話で、
            // **AI には手元へ書く口がそもそもありません**（D27 —— 落とし先は人の手元で、
            // 囲いはそこを 1 ミリも守らない。だから口を作らない）。
            //
            // `false` は推測ではなく**事実**です。画面の手元側にこの印は出しません。
            ai_writable: false,
        });
    }

    // 左右で同じ並び。**ディレクトリが先、あとは名前順。**
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(LocalListing {
        parent: here.parent().map(|up| up.to_string_lossy().into_owned()),
        path: here.to_string_lossy().into_owned(),
        entries,
    })
}

/// 持ち主の home。**Windows も見る**（配布対象・PRD §7）。
pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// **問いが出たことに、人が気づけるようにする**（Issue #30）。
///
/// 実機の言葉 ——
///
/// > パス入れるときに、アプリを前面に出せます？
/// > **私の場合、裏で聞かれていて気づかないですね**
///
/// `await_answer`（#29）で **AI は待てるように**なりましたが、
/// **人は問いが出たことに気づけません。**対になる穴でした。
/// 実測で「今日 4 回・昨日 4 回。半分以上で『押しましたか』の往復」。
///
/// **前面へは出しません。**同じ人がこう言っています ——
///
/// > **人によっては邪魔といいますが**、私の場合、裏で聞かれていて気づかない
///
/// **前面強制は「気づかない」を確実に解き、「邪魔」を確実に作ります。**
/// 後から強くするのは簡単で、**一度割り込まれた記憶は消せません。**
fn should_nudge(question_appeared: bool, window_focused: bool) -> bool {
    // **問いが消えたときに呼ばない。**橋は「変わった」で起きるので、
    // **人が答え終わった瞬間にも起きます。**そこで点滅させると、
    // **答えた直後に点滅する**という最悪の形になります。
    //
    // **既に窓を見ている人は、つつかない。**
    question_appeared && !window_focused
}

/// 問いが出たことを人へ伝える（Issue #30）。
///
/// **既定は点滅だけ**（Windows のタスクバー／macOS の Dock）。
/// 前面へ出すのは、**人が `attention.toml` で選んだとき**です ——
/// 報告者自身が「**人によっては邪魔**」と書いています。
///
/// ## 気づくまで続けます
///
/// `Informational` は**一瞬だけ**光ります。それでは
/// 「裏で聞かれていて気づかない」が直りません。
/// `Critical` は**窓を見るまで**続きます（前面へは出しません）。
pub(crate) fn nudge(app: &AppHandle) {
    use tauri::{Manager, UserAttentionType};
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // **焦点が読めない環境では、つつく側に倒す。**
    // 読めないことを理由に黙ると、#30 が直らないまま静かに戻ります。
    let focused = window.is_focused().unwrap_or(false);
    if !should_nudge(true, focused) {
        return;
    }

    let how = crate::attention::read(&attention_path(app));
    if how == crate::attention::How::Off {
        return;
    }

    // **見るまで続きます。**一瞬の点滅では、裏に居る人は気づきません。
    if let Err(error) = window.request_user_attention(Some(UserAttentionType::Critical)) {
        eprintln!("[sshboard] 窓へ知らせを出せません: {error}");
    }

    // **OS の通知でも呼ぶ**（2026-12-07）。点滅だけでは、30 分気づかれないことがありました。
    crate::call_person::show(app);

    if how == crate::attention::How::Front {
        // **選んだ人だけ。**既定では通りません。
        if let Err(error) = window.set_focus() {
            eprintln!("[sshboard] 窓を前へ出せません: {error}");
        }
    }
}

/// `attention.toml` の置き場。**`connections.toml` の隣**（他の設定と同じ並び）。
fn attention_path(app: &AppHandle) -> std::path::PathBuf {
    use tauri::Manager;
    app.try_state::<crate::connections_cmd::ConnectionsPath>()
        .and_then(|held| held.0.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(crate::attention::How::FILE)
}

/// いまの設定を画面へ。
#[tauri::command]
pub fn attention_how(app: AppHandle) -> String {
    crate::attention::read(&attention_path(&app))
        .word()
        .to_owned()
}

/// 画面から選ぶ。**人だけが呼べます**（MCP には出しません）——
/// AI が自分で「黙れ」と設定できたら、気づかせる仕掛けの意味がありません。
#[tauri::command]
pub fn attention_set(app: AppHandle, how: String) -> Result<(), ScreenFailure> {
    let chosen = match how.as_str() {
        "off" => crate::attention::How::Off,
        "flash" => crate::attention::How::Flash,
        "front" => crate::attention::How::Front,
        // 画面が出す選び方は 3 つだけです。ここへ来るのは画面の作りの誤りです。
        other => {
            return Err(ScreenFailure::unmapped(format!(
                "知らない選び方です: {other}"
            )))
        }
    };
    let path = attention_path(&app);
    crate::attention::write(&path, chosen)
        .map_err(|error| ScreenFailure::setting_unsaved(error.to_string()))
}

/// リモートのディレクトリとファイル名を繋ぐ。**`//` を作らない。**
fn join_remote(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches('/');
    format!("{dir}/{name}")
}

#[cfg(test)]
mod tests {
    use super::{join_remote, parse_mode, safe_local_name, should_nudge, ConnectFailure};

    /// **繋ぎ損ねた理由にも符丁を添える**（Issue #38）。画面はそこから表示の言語の文を組みます。
    #[test]
    fn a_failed_connect_carries_a_code_next_to_the_sentence() {
        use sshboard_engine::{EngineError, SshError};

        let refused =
            ConnectFailure::from(EngineError::Ssh(SshError::Authenticate("x".to_owned())));
        let sent = serde_json::to_value(&refused).unwrap();

        assert_eq!(sent["kind"], "other");
        assert_eq!(sent["message"], "認証が通りません: x");
        assert_eq!(sent["failure"]["code"], "authFailed");
        assert_eq!(sent["failure"]["detail"], "x");
    }

    /// 問いとして出すもの（パスフレーズ）は、今までどおり種類だけで返す。
    #[test]
    fn a_passphrase_question_stays_a_question() {
        let asked = ConnectFailure::from(sshboard_engine::EngineError::PassphraseNeeded {
            id: "test-a".to_owned(),
        });

        assert_eq!(
            serde_json::to_value(&asked).unwrap(),
            serde_json::json!({ "kind": "passphraseNeeded" })
        );
    }

    /// **権限は 8 進数 3〜4 桁だけ**（`u+x` の形や 5 桁は、打ち間違いとして断る）。
    #[test]
    fn a_mode_is_three_or_four_octal_digits_only() {
        assert_eq!(parse_mode("644"), Ok(0o644));
        assert_eq!(parse_mode(" 0750 "), Ok(0o750));
        assert!(parse_mode("888").is_err());
        assert!(parse_mode("64").is_err());
        assert!(parse_mode("07777").is_err());
        assert!(parse_mode("u+x").is_err());
    }

    /// **答えた直後に点滅させない**（Issue #30）。
    ///
    /// 橋は `watch` の「変わった」で起きるので、**人が答え終わった瞬間にも起きます。**
    /// そこを見落とすと、**答えたご褒美に点滅する**という最悪の形になります。
    #[test]
    fn a_question_that_just_cleared_never_flashes() {
        assert!(!should_nudge(false, false));
        assert!(!should_nudge(false, true));
    }

    /// **見ている人は、つつかない。**
    #[test]
    fn someone_already_looking_at_the_window_is_left_alone() {
        assert!(!should_nudge(true, true));
    }

    /// **裏に隠れているときだけ、知らせる。**これが #30 の本体。
    #[test]
    fn a_new_question_on_a_hidden_window_asks_for_attention() {
        assert!(should_nudge(true, false));
    }

    #[test]
    fn joining_a_directory_and_a_name_never_doubles_the_separator() {
        assert_eq!(join_remote("/srv/app", "a.tar.gz"), "/srv/app/a.tar.gz");
        assert_eq!(join_remote("/srv/app/", "a.tar.gz"), "/srv/app/a.tar.gz");
        assert_eq!(join_remote("/", "a.tar.gz"), "/a.tar.gz");
    }

    #[test]
    fn an_ordinary_file_name_is_accepted() {
        assert_eq!(safe_local_name("app.tar.gz"), Ok("app.tar.gz"));
        assert_eq!(
            safe_local_name("日本語 の 名前.txt"),
            Ok("日本語 の 名前.txt")
        );
    }

    #[test]
    fn a_name_that_climbs_out_of_the_chosen_directory_is_refused() {
        // **落とすファイル名を決めるのはサーバー**です（一覧はサーバーが返す）。
        // ここを通すと、繋いだ相手が手元の任意の場所へ書けることになります。
        for hostile in [
            "../secret",
            "../../.ssh/authorized_keys",
            "sub/dir.txt",
            "sub\\dir.txt",
            "/etc/passwd",
            "C:\\Windows\\x.dll",
            "..",
            ".",
            "",
            "   ",
        ] {
            assert!(
                safe_local_name(hostile).is_err(),
                "{hostile} を落とし先の名前として通している"
            );
        }
    }
}

/// 何が起きたかの記録。**新しい順。**
///
/// 画面と MCP で**同じ 1 つ**を見ます。片方にしか出ない失敗を作らないため。
#[tauri::command]
pub async fn diagnostics_recent(
    limit: Option<usize>,
    engine: State<'_, Arc<Engine>>,
) -> Result<Vec<Event>, String> {
    Ok(engine.diagnostics().recent(limit.unwrap_or(200)))
}

// --- 端末（D29） -------------------------------------------------------------

/// 握りが変わったことを画面へ配るイベント。
pub const CONSOLE_EVENT: &str = "console://holder";

/// **開いている端末ぜんぶが変わった**（分割・2026-10-06）。
///
/// 握っている側だけでは、**画面は「何枚描けばよいか」が分かりません。**
/// 同じ接続に 2 枚開いた日に片方が画面に出ないと、
/// **「AI からは見えて人からは見えない端末」**ができます（D29 を壊します）。
pub const CONSOLES_EVENT: &str = "console://list";

/// 誰が握っているか。**画面はこれを見て入力を締めます。**
fn holder_name(holder: Option<Actor>) -> Option<&'static str> {
    holder.map(|held| match held {
        Actor::Human => "human",
        Actor::Ai => "ai",
    })
}

/// 握りの変化を画面へ押し出す。
///
/// **AI が握った瞬間に、人の側の入力が締まる**必要があります（D29）。
/// 画面が知らないまま AI が打っている、を作らないため。
/// 開いている端末の一覧を画面へ押し出す（分割）。
pub fn spawn_consoles_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_consoles();
        while watching.changed().await.is_ok() {
            // **借用を `await` へ持ち越さない。**持ち越すと、この橋が
            // スレッド間で送れなくなります（コンパイラが止めました）。
            let all: Vec<ConsolePane> = watching
                .borrow()
                .iter()
                .map(|facts| ConsolePane {
                    id: facts.id,
                    connection: facts.connection.clone(),
                    holder: holder_name(Some(facts.holder))
                        .unwrap_or("human")
                        .to_string(),
                })
                .collect();
            if let Err(error) = app.emit(CONSOLES_EVENT, all) {
                eprintln!("[sshboard] 端末の一覧を画面へ渡せません: {error}");
            }
        }
    });
}

pub fn spawn_console_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_console();
        while watching.changed().await.is_ok() {
            // **借用を `await` へ持ち越さない。**持ち越すと、この橋が
            // スレッド間で送れなくなる（コンパイラが止めた）。
            let holder = holder_name(*watching.borrow()).map(|name| name.to_string());
            let state = ConsoleState {
                holder,
                connection: engine.console_connection().await,
            };
            if let Err(error) = app.emit(CONSOLE_EVENT, state) {
                eprintln!("[sshboard] 握りの変化を画面へ渡せません: {error}");
            }
        }
    });
}

// --- AI からの頼み（D42） ------------------------------------------------

/// **AI が端末を使いたいと言っていること**を画面へ配るイベント。
pub const CONSOLE_REQUEST_EVENT: &str = "console://request";

/// 頼みの変化を画面へ押し出す。
///
/// **出せない問いは、無いのと同じ**です。実機の指摘（2026-09-06）:
/// 「AI からのアクションが分からないので、アラートで人に気づかせないと」。
pub fn spawn_console_request_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_console_request();
        while watching.changed().await.is_ok() {
            let asked_by = holder_name(*watching.borrow()).map(|name| name.to_string());
            if asked_by.is_some() {
                nudge(&app);
            }
            if let Err(error) = app.emit(CONSOLE_REQUEST_EVENT, asked_by) {
                eprintln!("[sshboard] 端末の頼みを画面へ渡せません: {error}");
            }
        }
    });
}

/// いま誰かが端末を使いたいと言っているか。**起動直後の取りこぼし対策。**
#[tauri::command]
pub async fn console_request(engine: State<'_, Arc<Engine>>) -> Result<Option<String>, String> {
    Ok(holder_name(engine.console_request().await).map(|name| name.to_string()))
}

/// 人が答える（D42）。**答えられるのは人だけ。**
#[tauri::command]
pub async fn console_answer(
    allow: bool,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_answer(Actor::Human, allow)
        .await
        .map_err(ScreenFailure::from)
}

// --- 状態を変える操作の承認（D45 / D47 / Issue #17） ------------------------

/// 走らせてよいかを人へ問うイベント。
pub const OPERATION_REQUEST_EVENT: &str = "operation://request";

/// 問いの中身。**実際に打つものを人へ見せます** ——
/// 「restart-httpd を許可しますか」だけでは、何が走るのか読めません。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OperationAsk {
    pub id: String,
    pub runs: String,
    /// **人がその場でパスワードを入れる必要があるか**（D48 / Issue #19）。
    pub needs_secret: bool,
    /// **どの接続で走るか**（識別子だけ）。2 本開いていると、どちらで許すのか分からなかった。
    pub connection: String,
}

impl From<EngineOperationAsk> for OperationAsk {
    fn from(asked: EngineOperationAsk) -> Self {
        Self {
            id: asked.id,
            runs: asked.runs,
            needs_secret: asked.needs_secret,
            connection: asked.connection,
        }
    }
}

pub fn spawn_operation_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_operation_request();
        while watching.changed().await.is_ok() {
            let asked: Option<OperationAsk> = watching.borrow().clone().map(OperationAsk::from);
            if asked.is_some() {
                nudge(&app);
            }
            if let Err(error) = app.emit(OPERATION_REQUEST_EVENT, asked) {
                eprintln!("[sshboard] 操作の問いを画面へ渡せません: {error}");
            }
        }
    });
}

// --- 転送の列（UI 案・2 枚目） ------------------------------------------------

/// 1 行を画面へ渡すイベント。
pub const TRANSFER_EVENT: &str = "transfer://line";

/// 画面へ渡す 1 件。
///
/// **`Actor` と `Direction` を文字へ直すのはここ**です ——
/// エンジンの型に serde を付けると、**エンジンが画面の都合を知る**ことになります
/// （`sshboard-band` の `Actor` と同じ立場）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TransferLine {
    pub seq: u64,
    /// `"human"` か `"ai"`。**ここが列の値打ち。**
    pub actor: &'static str,
    /// `"up"` か `"down"`。
    pub direction: &'static str,
    pub what: String,
    pub bytes: u64,
    /// `"done"` か `"refused"`。
    pub outcome: &'static str,
    /// 止めた理由。**「止めました」だけでは、人は次に何をすればいいか分かりません。**
    pub why: Option<String>,
}

impl From<sshboard_engine::Transfer> for TransferLine {
    fn from(line: sshboard_engine::Transfer) -> Self {
        use sshboard_engine::{Direction, Outcome};
        let (outcome, why) = match line.outcome {
            Outcome::Done => ("done", None),
            Outcome::Refused { why } => ("refused", Some(why)),
        };
        Self {
            seq: line.seq,
            actor: match line.actor {
                Actor::Human => "human",
                Actor::Ai => "ai",
            },
            direction: match line.direction {
                Direction::Up => "up",
                Direction::Down => "down",
            },
            what: line.what,
            bytes: line.bytes,
            outcome,
            why,
        }
    }
}

/// いままでの転送。**起動直後の取りこぼし対策。**
#[tauri::command]
pub async fn transfers_recent(engine: State<'_, Arc<Engine>>) -> Result<Vec<TransferLine>, String> {
    // **`Result` で返します。**参照を受ける `async` の命令は、
    // Tauri の決まりで `Result` でないと組み立てられません。
    Ok(engine
        .transfers()
        .await
        .into_iter()
        .map(TransferLine::from)
        .collect())
}

/// 1 行ずつ画面へ押し出す。
pub fn spawn_transfer_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_transfers();
        while watching.changed().await.is_ok() {
            let line: Option<TransferLine> = watching.borrow().clone().map(TransferLine::from);
            if let Some(line) = line {
                if let Err(error) = app.emit(TRANSFER_EVENT, line) {
                    eprintln!("[sshboard] 転送の行を画面へ渡せません: {error}");
                }
            }
        }
    });
}

/// **AI が出した提案**を画面へ渡すイベント（実運用の報告・2026-10-23）。
pub const OPERATION_PROPOSAL_EVENT: &str = "operation://proposal";

/// 提案を画面へ押し出す。
///
/// **提案が人の目に触れないと、操作は画面の外へ出ます** ——
/// 本番でまさにそれが起きました（記録も残らない経路へ流れた）。
pub fn spawn_proposal_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_operation_proposal();
        while watching.changed().await.is_ok() {
            let asked: Option<OperationProposal> = watching.borrow().clone();
            if asked.is_some() {
                nudge(&app);
            }
            if let Err(error) = app.emit(OPERATION_PROPOSAL_EVENT, asked) {
                eprintln!("[sshboard] 操作の提案を画面へ渡せません: {error}");
            }
        }
    });
}

/// いま人に問うている操作。**起動直後の取りこぼし対策。**
/// AI が出した提案（まだ登録されていません）。
#[tauri::command]
pub fn operation_proposal(engine: State<'_, Arc<Engine>>) -> Option<OperationProposal> {
    engine.operation_proposal()
}

/// **人が提案を登録する。**`operations.toml` へ追記します。
///
/// **この口は画面にしか在りません。**MCP には出していないので、
/// **AI が `operations.toml` を書く道は 1 本もありません**（D22 / D27）。
///
/// **登録しても走りません。**走るときは承認の問いを通ります（D42）——
/// 1 回の押下にまとめたら、それは手順を増やした `run_command` です（D3）。
#[tauri::command]
pub fn operation_register(
    proposal: OperationProposal,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    // **同じ id が在れば、先にここで断る。**エンジンも同じ所で断りますが、
    // あちらの理由は文で届くので、画面が自分の言語で言えるようにします。
    // 一覧が読めないときは、エンジンにそのまま断らせます（理由はあちらが持っています）。
    let already = engine
        .operations()
        .is_ok_and(|held| held.get(&proposal.id).is_some());
    if already {
        return Err(ScreenFailure::operation_exists(
            &proposal.id,
            engine.operations_path().display().to_string(),
        ));
    }
    // そのあとの値の断りは「足すと一覧が読めなくなる」です。どのファイルの話かを添えます。
    engine.register_operation(&proposal).map_err(|error| {
        ScreenFailure::from_operation_register(
            error,
            engine.operations_path().display().to_string(),
        )
    })
}

/// **人が提案を断る。**何も書きません。
#[tauri::command]
pub fn operation_dismiss(engine: State<'_, Arc<Engine>>) {
    engine.dismiss_proposal();
}

#[tauri::command]
pub async fn operation_request(
    engine: State<'_, Arc<Engine>>,
) -> Result<Option<OperationAsk>, String> {
    Ok(engine.operation_request().map(OperationAsk::from))
}

/// 人が答える（D47 / D48）。**答えられるのは人だけ。**
///
/// `secret` は **人が画面でその場で入れたパスワードだけ**が入ります。
/// **保存しません。**許可 1 回ぶんと一緒に持ち、走った瞬間に捨てます
/// （`Engine::answer_operation`）。
///
/// **ここから記録へ 1 バイトも流しません。**エラーにも載せません ——
/// 載せると診断ログに残ります。
#[tauri::command]
pub async fn operation_answer(
    allow: bool,
    secret: Option<String>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .answer_operation(Actor::Human, allow, secret)
        .await
        .map_err(ScreenFailure::from)
}

// --- 今後も許可（D47 改・2026-10-26）------------------------------------------

/// 許可を続けている 1 件。**操作 id × 接続**（接続は識別子だけ）。
#[derive(Serialize, Clone)]
pub struct Standing {
    pub operation: String,
    pub connection: String,
}

/// **外すまで許可する。**いま出ている問いの操作を、その接続で。
/// パスワードの要る問いは、入れたものを**アプリを閉じるまで覚えます**（ディスクには書かない）。
#[tauri::command]
pub async fn operation_answer_standing(
    engine: State<'_, Arc<Engine>>,
    secret: Option<String>,
) -> Result<(), ScreenFailure> {
    // **パスワードを待つ問いに、何も入れずに押したか。**エンジンはそれを文で断るので、
    // 画面が自分の言語で言えるように、先にここで控えます（秘密そのものは見ません）。
    let lacks_password = secret.as_deref().unwrap_or_default().is_empty()
        && engine
            .operation_request()
            .is_some_and(|asked| asked.needs_secret);
    engine
        .answer_operation_standing(Actor::Human, secret)
        .await
        .map_err(|error| ScreenFailure::from_standing_answer(error, lacks_password))
}

/// 許可を続けている操作の一覧（設定の枠が出す）。
#[tauri::command]
pub async fn standing_list(engine: State<'_, Arc<Engine>>) -> Result<Vec<Standing>, String> {
    Ok(engine
        .standing_allowances()
        .await
        .into_iter()
        .map(|held| Standing {
            operation: held.operation,
            connection: held.connection,
        })
        .collect())
}

/// 1 件外す。**次からまた尋ねます。**
#[tauri::command]
pub async fn standing_revoke(
    operation: String,
    connection: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), String> {
    engine
        .revoke_standing(Actor::Human, &operation, &connection)
        .await;
    Ok(())
}

/// 全部外す。**［AI を止める］が呼びます。**
///
/// **端末の期限付きの許可も外します**（2026-11-16）。止めたのに許可だけ残る、を作らない。
#[tauri::command]
pub async fn standing_revoke_all(engine: State<'_, Arc<Engine>>) -> Result<(), String> {
    engine.revoke_all_standing(Actor::Human).await;
    engine.console_grant_revoke(Actor::Human).await;
    Ok(())
}

// --- 画面を「こちらを見て」と動かす（D44 / Issue #15） ----------------------

/// 見てほしい画面を配るイベント。
pub const SHOW_VIEW_EVENT: &str = "view://show";

/// MCP から「こちらを見てください」を受ける口。
///
/// **届けるだけ**です。実際に切り替えるかは画面が決めます —— 人が問いに答えている
/// 最中・入力欄に打っている最中・直前に自分で切り替えた直後は動きません
/// （`view-request.ts` の `canFollow`）。**AI に画面を奪わせません。**
pub struct TauriShowView {
    app: AppHandle,
}

impl TauriShowView {
    pub fn new(app: AppHandle) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self { app })
    }
}

impl sshboard_mcp::ShowView for TauriShowView {
    fn show<'a>(
        &'a self,
        view: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            self.app
                .emit(SHOW_VIEW_EVENT, view.to_owned())
                .map_err(|error| format!("画面へ渡せません: {error}"))
        })
    }

    /// エージェント専用カーソル（2026-11-12）。**画面の中だけ**で動き、人のマウスは使いません。
    fn act<'a>(
        &'a self,
        act: &'a sshboard_mcp::AgentAct,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<sshboard_mcp::ActOutcome, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let Some(cursor) = tauri::Manager::try_state::<
                std::sync::Arc<crate::agent_cursor::AgentCursor>,
            >(&self.app) else {
                return Err("the agent cursor is not ready yet - try again in a moment".to_string());
            };
            let cursor = std::sync::Arc::clone(&cursor);
            cursor.act(act).await
        })
    }
}

// --- パスフレーズの頼み（Issue #13） --------------------------------------

/// **どの接続がパスフレーズ待ちか**を画面へ配るイベント。
pub const PASSPHRASE_REQUEST_EVENT: &str = "passphrase://request";

/// 頼みの変化を画面へ押し出す。
///
/// **出せない画面を案内しない**（Issue #13）。実機で、AI から繋ぐと
/// 「画面で人が入れてください」と返るのに**問いがどこにも出ず**、
/// 人が「何も出ていない」と返す往復が起きました。
pub fn spawn_passphrase_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_passphrase_request();
        while watching.changed().await.is_ok() {
            let waiting: Option<String> = watching.borrow().clone();
            if waiting.is_some() {
                nudge(&app);
            }
            if let Err(error) = app.emit(PASSPHRASE_REQUEST_EVENT, waiting) {
                eprintln!("[sshboard] パスフレーズの頼みを画面へ渡せません: {error}");
            }
        }
    });
}

/// いまパスフレーズ待ちの接続。**起動直後の取りこぼし対策。**
#[tauri::command]
pub async fn passphrase_request(engine: State<'_, Arc<Engine>>) -> Result<Option<String>, String> {
    Ok(engine.passphrase_request())
}

/// 人が問いを閉じた。**断るのも答えのうち。**
#[tauri::command]
pub async fn passphrase_dismiss(engine: State<'_, Arc<Engine>>) -> Result<(), String> {
    engine.clear_passphrase_request();
    Ok(())
}

// --- ホスト鍵の問い（Issue #26） ------------------------------------------

/// **どの接続がホスト鍵の確認待ちか**を画面へ配るイベント。
pub const HOST_KEY_REQUEST_EVENT: &str = "host-key://request";

/// 頼みの変化を画面へ押し出す。
///
/// **#24 で型は作ったのに、ここが無かった**（Issue #26）。
/// `pending_status` は `waitingForHostKey` を返すので **AI からは見えるのに、
/// 人の画面には何も出ず**、赤帯が `[object Object]` になっていました。
/// **見えるのに答えられないのは、見えないより悪い**です。
pub fn spawn_host_key_bridge(app: AppHandle, engine: Arc<Engine>) {
    tauri::async_runtime::spawn(async move {
        let mut watching = engine.subscribe_host_key_request();
        while watching.changed().await.is_ok() {
            let waiting = watching.borrow().clone();
            if waiting.is_some() {
                nudge(&app);
            }
            if let Err(error) = app.emit(HOST_KEY_REQUEST_EVENT, waiting) {
                eprintln!("[sshboard] ホスト鍵の頼みを画面へ渡せません: {error}");
            }
        }
    });
}

/// いまホスト鍵待ちの接続。**起動直後の取りこぼし対策。**
#[tauri::command]
pub async fn host_key_request(
    engine: State<'_, Arc<Engine>>,
) -> Result<Option<sshboard_engine::HostKeyAsk>, String> {
    Ok(engine.host_key_request())
}

/// 人が承認した。**指紋を登録し、次から聞かれないようにする。**
#[tauri::command]
pub async fn host_key_trust(
    id: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .trust_host_key(Actor::Human, &id)
        .await
        .map_err(ScreenFailure::from)
}

/// 人が断った。**断るのも答えのうち。**畳まないと「まだ待っている」と言い続けます。
#[tauri::command]
pub async fn host_key_refuse(
    id: String,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .refuse_host_key(Actor::Human, &id)
        .await
        .map_err(ScreenFailure::from)
}

/// 端末を開いて握る。**人の操作。**
#[tauri::command]
pub async fn console_open(
    cols: u32,
    rows: u32,
    engine: State<'_, Arc<Engine>>,
) -> Result<bool, ScreenFailure> {
    // **新しく立てたのか、受け取ったのか**を画面へ返します（Issue #21）。
    // **黙って別のシェルになるのが一番危ない** —— 人が `su -` した状態も、
    // カレントディレクトリも、実行中のジョブも消えるためです。
    let opened = engine
        .console_open(Actor::Human, None, cols.max(20), rows.max(5))
        .await
        .map_err(ScreenFailure::from)?;
    Ok(matches!(opened, sshboard_engine::ConsoleOpened::Fresh))
}

/// 打ち込む。**握っている側だけ**（Engine が判断します）。
///
/// **帯へは載せません**（D29）。1 キーずつ載せると帯が溢れ、
/// 受け取り待ちを挟むと端末が使い物になりません。
#[tauri::command]
pub async fn console_type(
    bytes: Vec<u8>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_type(Actor::Human, None, &bytes)
        .await
        .map_err(ScreenFailure::from)
}

/// 端末の大きさの下限。**これより小さい値を実行体へ渡さない**（シェルの折り返しが壊れる）。
const MIN_COLS: u32 = 20;
const MIN_ROWS: u32 = 5;

#[tauri::command]
pub async fn console_resize(
    cols: u32,
    rows: u32,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_resize(None, cols.max(MIN_COLS), rows.max(MIN_ROWS))
        .await
        .map_err(ScreenFailure::from)
}

/// 取り返す。**人は常に勝ちます**（D29）。
#[tauri::command]
pub async fn console_take(
    connection: Option<String>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    // **面の［取り返す］は、その面の接続を名指しします**（2026-12-07）。
    // 名指しが無ければ、いままでどおり人の画面の宛先。
    engine
        .console_take(Actor::Human, connection.as_deref())
        .await
        .map_err(ScreenFailure::from)
}

/// **人の側から AI へ渡す**（案・1 枚目「AI に渡す」）。
///
/// **この口は画面にしかありません。**MCP には出しません ——
/// 出すと AI が自分へ渡せて、D42（AI が握るには人の許可が要る）が無くなります。
///
/// 人へ問い直しません。**押したことが許可**です。
#[tauri::command]
pub async fn console_give(
    on: Option<String>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_give(on.as_deref())
        .await
        .map_err(ScreenFailure::from)
}

/// 止める。**失敗しません**（D29 の停止ボタン）。
#[tauri::command]
pub async fn console_stop(engine: State<'_, Arc<Engine>>) -> Result<(), ScreenFailure> {
    // **人は常に勝つ**（D29）。握っているのが AI でも止められます。
    engine
        .console_stop(Actor::Human, None)
        .await
        .map_err(ScreenFailure::from)?;
    Ok(())
}

/// 端末 1 枚の見え方（分割・2026-10-06）。
///
/// **番号を画面へ出します。**人が口で「②を見て」と言えて、
/// AI も同じ番号で指せる（PRD §4-0 の「同じ視点」）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConsolePane {
    pub id: u64,
    /// どの接続か。**識別子だけ**（ホスト名は入りません）。
    pub connection: String,
    /// `"human"` / `"ai"`。
    pub holder: String,
}

/// 開いている端末ぜんぶ。**画面はこれを見て、何枚描くかを決めます。**
#[tauri::command]
pub async fn console_list(engine: State<'_, Arc<Engine>>) -> Result<Vec<ConsolePane>, String> {
    Ok(engine
        .console_list()
        .await
        .into_iter()
        .map(|facts| ConsolePane {
            id: facts.id,
            connection: facts.connection,
            holder: holder_name(Some(facts.holder))
                .unwrap_or("human")
                .to_string(),
        })
        .collect())
}

/// **画面にいま何が見えているかを言う**（PRD §4-0 の「同じ視点」・2026-10-07）。
///
/// 言わないと、AI は**宛先の接続から推測するしかありません。**
/// 推測は、同じサーバに 2 枚開いた日に必ず外れます ——
/// **両方「人が見ている」になり、タブに隠れた 3 枚目まで true** になります。
///
/// **端末の面を離れたら空を言います。**人がファイルの面を見ているなら、
/// 端末は 1 枚も見えていません。それを AI が知れることが「同じ視点」です。
#[tauri::command]
pub async fn console_on_screen(
    shown: Vec<u64>,
    typing_into: Option<u64>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), String> {
    engine.report_on_screen(shown, typing_into).await;
    Ok(())
}

/// **もう 1 枚、新しく開く**（分割）。返るのは新しい番号。
///
/// `console_open` は「在るなら握り直す」です（Issue #21）。
/// **こちらは毎回新しいシェル**で、同じサーバに 2 枚入るための口です。
#[tauri::command]
pub async fn console_open_another(
    connection_id: String,
    cols: u32,
    rows: u32,
    engine: State<'_, Arc<Engine>>,
) -> Result<u64, ScreenFailure> {
    engine
        .console_open_new(Actor::Human, &connection_id, cols.max(20), rows.max(5))
        .await
        .map_err(ScreenFailure::from)
}

/// 番号で打ち込む（分割）。**どの面へ打ったかが曖昧にならない。**
#[tauri::command]
pub async fn console_type_into(
    console_id: u64,
    bytes: Vec<u8>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_type_into(Actor::Human, console_id, &bytes)
        .await
        .map_err(ScreenFailure::from)
}

/// 番号で取り返す（面の［取り返す］）。**人は常に勝ちます。**
///
/// 接続の名前で指す `console_take` は、同じ接続に 2 枚ある日に断ります
/// （どちらの話か決められない）。面は自分の番号を知っているので、番号で指します。
#[tauri::command]
pub async fn console_take_of(
    console_id: u64,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_take_of(Actor::Human, console_id)
        .await
        .map_err(ScreenFailure::from)
}

/// 番号で指した面へ、窓の大きさを伝える。**面ごとに大きさが違う**（2 枚並べた日）。
#[tauri::command]
pub async fn console_resize_of(
    console_id: u64,
    cols: u32,
    rows: u32,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_resize_of(console_id, cols.max(MIN_COLS), rows.max(MIN_ROWS))
        .await
        .map_err(ScreenFailure::from)
}

/// 番号で止める（分割）。**人は常に勝ちます**（D29）。
#[tauri::command]
pub async fn console_stop_of(
    console_id: u64,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    engine
        .console_stop_of(Actor::Human, console_id)
        .await
        .map_err(ScreenFailure::from)
}

/// 端末の今。**握っている側と、どの接続のものか**を一緒に返します。
///
/// 別々に返すと、画面で組み合わせるときに食い違います（D25 で実際に食い違った）。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleState {
    /// `"human"` / `"ai"` / `null`。
    pub holder: Option<String>,
    /// **どの接続の端末か**（識別子だけ）。
    pub connection: Option<String>,
}

/// 端末の今を読む。**画面を開いた直後に読みます。**
#[tauri::command]
pub async fn console_holder(engine: State<'_, Arc<Engine>>) -> Result<ConsoleState, String> {
    Ok(ConsoleState {
        // **宛先の端末の話だけ**をします（D60）。
        holder: holder_name(engine.console_holder_active().await).map(|name| name.to_string()),
        connection: engine.console_connection().await,
    })
}
