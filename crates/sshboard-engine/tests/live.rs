//! 実行体を実機で。**サーバーが無い環境でも走ります**（product-baseline §4）。
//!
//! 建てるには `sh tools/test-server/up.sh`。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_diag::Diagnostics;
use sshboard_engine::{Engine, EngineError, OnConflict};
use sshboard_ssh::{Auth, Landing, SshError, SshSession, Target, WriteScope};
use sshboard_stream::OutputStream;

mod common;
use common::toml_string;

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";

async fn server_is_up() -> bool {
    tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok()
}

/// テスト用サーバーの指紋。**1 回だけ調べて使い回す**（sshd の MaxStartups 対策）。
static FINGERPRINT: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

async fn known_fingerprint() -> &'static String {
    FINGERPRINT
        .get_or_init(|| async {
            let target = Target {
                id: Some("local".into()),
                host: HOST.into(),
                port: PORT,
                user: USER.into(),
                pinned_fingerprint: None,
                known_hosts: String::new(),
                write_scope: WriteScope::default(),
            };
            match SshSession::connect(&target, &Auth::Agent, Band::new(), &Diagnostics::new()).await
            {
                Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
                Ok(_) => panic!("初見のホストを通している"),
                Err(other) => panic!("繋げません: {other}"),
            }
        })
        .await
}

/// 接続一覧を 1 件だけ書いた一時ファイルを作る。
async fn registry(dir: &tempfile::TempDir, write_roots: &[&str]) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let roots = write_roots
        .iter()
        .map(|r| format!("\"{r}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
         fingerprint = \"{}\"\ntag = \"test\"\nwrite_roots = [{roots}]\n",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    path
}

/// **繋がずに済む一覧**（Issue #8 の追跡テスト用）。
///
/// `registry` は指紋を取るために**実際にサーバーへ繋ぎます。**
/// 1 本も繋がないテストがそこで落ちると、**サーバーの有無を試している**ことになり、
/// **見たいものを見ていません**（実際に CI の macOS で
/// `Connection refused (os error 61)` で落ちました）。
fn registry_offline(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        format!(
            "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
             host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\ntag = \"test\"\n"
        ),
    )
    .expect("接続一覧を書けない");
    path
}

/// 同じ相手を 2 つの識別子で登録する。**別々の接続として開けるか**を見るため。
async fn registry_pair(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let fingerprint = known_fingerprint().await;
    let one = |id: &str, name: &str| {
        format!(
            "[[connections]]\nid = \"{id}\"\nname = \"{name}\"\n\
             host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
             fingerprint = \"{fingerprint}\"\n"
        )
    };
    std::fs::write(
        &path,
        format!(
            "version = 1\n\n{}\n{}",
            one("first", "One"),
            one("second", "Two")
        ),
    )
    .expect("接続一覧を書けない");
    path
}

fn engine_at(path: PathBuf) -> Engine {
    Engine::new(Band::new(), Arc::new(OutputStream::new()), path)
}

/// AI に端末を開かせる。**D42 が入ったので、頼んで人が許すまで開けません。**
async fn ai_console_open(engine: &Engine) {
    let asked = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(asked, Err(EngineError::ConsoleApprovalNeeded)),
        "AI が許可なく端末を開けてしまう: {asked:?}"
    );
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");
    engine
        .console_open(Actor::Ai, None, 80, 24)
        .await
        .expect("許可したのに開けない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Ai));
}

#[tokio::test]
async fn nothing_can_be_done_before_a_connection_is_open() {
    // **繋がっていないのに動く経路があってはいけない**（裏で張ってしまうから）。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));

    assert!(engine.active().await.is_none());
    assert!(matches!(
        engine.list_dir(Actor::Ai, "/").await,
        Err(EngineError::NotConnected)
    ));
    assert!(matches!(
        engine.upload_bytes(Actor::Human, "/tmp/x", b"x").await,
        Err(EngineError::NotConnected)
    ));
}

#[tokio::test]
async fn an_unknown_connection_is_named_in_the_refusal() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));

    let result = engine.connect(Actor::Ai, "does-not-exist", None).await;

    match result {
        Err(EngineError::UnknownConnection(id)) => assert_eq!(id, "does-not-exist"),
        other => panic!("識別子を返していない: {:?}", other.map(|o| o.id)),
    }
}

#[tokio::test]
async fn opening_a_connection_publishes_it_and_carries_the_write_scope() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    let mut watching = engine.subscribe();

    let opened = engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    assert_eq!(opened.id, "local");
    assert_eq!(
        opened.write.ai_roots,
        vec!["/home/probe/upload".to_string()]
    );
    assert!(opened.write.human_unrestricted);
    assert!(opened.fingerprint.starts_with("SHA256:"));

    // **画面が知らないまま繋がっている、を作らない。**
    watching.changed().await.expect("配られていない");
    assert_eq!(
        watching
            .borrow()
            .first()
            .map(|o: &sshboard_engine::Opened| o.id.clone()),
        Some("local".to_string())
    );

    assert_eq!(engine.active().await.map(|o| o.id), Some("local".into()));
}

/// **書き込み先を足したら、繋いだままの接続にもすぐ効く。**
///
/// 一覧には足した場所が出ているのに、AI が書くと「許可の外」で断られ続け、
/// 繋ぎ直すまで効かない、という報告があった。一覧が効いて見えるので、
/// 人も AI も「まだ効いていない」とは気づけない。
#[tokio::test]
async fn a_write_root_added_while_connected_takes_effect_without_reconnecting() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    assert!(!engine.ai_may_write("/home/probe/added/x.txt", false).await);

    // 繋いだまま、外から一覧を書き換える。
    registry(&dir, &["/home/probe/upload", "/home/probe/added"]).await;

    assert!(
        engine.ai_may_write("/home/probe/added/x.txt", false).await,
        "足した場所が、繋いだままの接続に効いていない"
    );
    assert_eq!(
        engine.active().await.map(|o| o.write.ai_roots),
        Some(vec![
            "/home/probe/upload".to_string(),
            "/home/probe/added".to_string()
        ]),
        "人へ見せる許可の一覧が、判定と食い違っている"
    );
}

/// **削った書き込み先には、繋いだままでも書けなくなる。**
///
/// 足した側より危ない —— 写しのままだと、人が外したはずの場所に AI が書けてしまう。
#[tokio::test]
async fn a_write_root_removed_while_connected_stops_ai_writes_at_once() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    assert!(engine.ai_may_write("/home/probe/upload/x.txt", false).await);

    registry(&dir, &[]).await;

    assert!(
        !engine.ai_may_write("/home/probe/upload/x.txt", false).await,
        "外した場所に、繋いだままの AI がまだ書ける"
    );
    let refused = engine
        .upload_bytes(Actor::Ai, "/home/probe/upload/removed.txt", b"x")
        .await;
    assert!(
        matches!(refused, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "外した場所への AI の書き込みが断られていない: {refused:?}"
    );
}

/// 毎回違う名前。**前の回の残りに当たって、通ったことにしない。**
fn fresh_name(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{prefix}-{}-{nanos}", std::process::id())
}

/// **まだ無い場所を足しても、繋いだまま作れる。**
///
/// 「足した書き込み先が繋ぎ直すまで効かない。足したのは、まだ実際には無い
/// フォルダだった」という報告があった。無いパスのときだけ起きる穴が無いかを見る。
#[tokio::test]
async fn a_write_root_that_does_not_exist_yet_can_be_made_without_reconnecting() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let fresh = format!("/home/probe/{}", fresh_name("not-yet"));
    registry(&dir, &["/home/probe/upload", &fresh]).await;

    let inner = format!("{fresh}/shop/1");
    engine
        .ensure_dir(Actor::Ai, &inner)
        .await
        .expect("まだ無い書き込み先の下を、繋いだまま作れない");
    engine
        .upload_bytes(Actor::Ai, &format!("{inner}/a.txt"), b"ok")
        .await
        .expect("作った所へ、繋いだまま上げられない");
}

/// **OS の権限で断られたら、sshboard の設定のせいではないと言う。**
///
/// 「Permission denied」だけだと、人は sshboard の許可が足りないと受け取り、
/// 書き込み先を広げる・版を上げる・繋ぎ直す、を繰り返した（報告より）。
/// 直す所はサーバー上の持ち主と権限なので、**親の持ち主と権限を添える。**
#[tokio::test]
async fn a_permission_denied_by_the_server_says_it_is_not_sshboards_setting() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    // 囲いは `/` まで広げる。**断るのは sshboard ではなく OS** にするため。
    let engine = engine_at(registry(&dir, &["/"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let made = engine
        .ensure_dir(Actor::Ai, &format!("/{}", fresh_name("no-permission")))
        .await;
    let uploaded = engine
        .upload_bytes(
            Actor::Ai,
            &format!("/{}.txt", fresh_name("no-permission")),
            b"x",
        )
        .await;

    for (what, result) in [("フォルダ", made.map(|_| 0)), ("ファイル", uploaded)] {
        let said = match result {
            Err(error) => error.to_string(),
            Ok(_) => panic!("{what}: 一般のユーザーが / の直下に書けてしまった"),
        };
        assert!(
            said.contains("sshboard の設定を変えても通りません"),
            "{what}: sshboard の設定のせいではないと言っていない: {said}"
        );
        assert!(
            said.contains("親 / ") && said.contains("権限 0"),
            "{what}: 親の持ち主と権限を添えていない: {said}"
        );
    }
}

#[tokio::test]
async fn what_the_engine_publishes_carries_no_host_and_no_user() {
    // **AI へホストと利用者名を渡さない**（CLAUDE.md 禁止事項 5）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    let opened = engine
        .connect(Actor::Ai, "local", None)
        .await
        .expect("繋がらない");

    let rendered = format!("{opened:?}");
    assert!(!rendered.contains(USER), "利用者名が漏れている: {rendered}");
    assert!(!rendered.contains(HOST), "ホストが漏れている: {rendered}");
}

#[tokio::test]
async fn the_same_connection_is_not_opened_twice() {
    // **裏で見えない SSH を 1 本も増やさない**（PRD §4-1）。ここが崩れたら製品の意味が消える。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let again = engine.connect(Actor::Ai, "local", None).await;

    assert!(
        matches!(again, Err(EngineError::AlreadyConnected { .. })),
        "同じ相手を二重に開いている"
    );
    assert_eq!(engine.open_connections().await.len(), 1);
}

#[tokio::test]
async fn disconnecting_clears_the_current_connection_and_is_safe_to_repeat() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    assert_eq!(
        engine.disconnect(Actor::Human, None).await.map(|o| o.id),
        Some("local".to_string())
    );
    assert!(engine.active().await.is_none());
    // 2 回目は「何も開いていなかった」。**失敗にしない。**
    assert!(engine.disconnect(Actor::Human, None).await.is_none());
}

#[tokio::test]
async fn an_ai_upload_is_bounded_by_the_write_roots_of_that_connection() {
    // **D22 を、接続一覧の設定から実機まで通しで確かめる。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    engine
        .ensure_dir(Actor::Ai, "/home/probe/upload")
        .await
        .expect("囲いの中なのに作れない");
    engine
        .upload_bytes(Actor::Ai, "/home/probe/upload/via-engine.txt", b"engine")
        .await
        .expect("囲いの中なのに上げられない");

    let refused = engine
        .upload_bytes(Actor::Ai, "/home/probe/outside.txt", b"nope")
        .await;
    assert!(
        matches!(refused, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "囲いの外へ AI が書けている: {refused:?}"
    );

    let back = engine
        .read_file(Actor::Human, "/home/probe/upload/via-engine.txt")
        .await
        .expect("読み戻せない");
    assert_eq!(back, b"engine");
}

#[tokio::test]
async fn a_local_file_is_uploaded_byte_for_byte() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    // テキストとして触ると壊れる中身で確かめる。
    let payload: Vec<u8> = b"\x00\xff\r\n\xe3\x81\x82".to_vec();
    let local = dir.path().join("artifact.bin");
    std::fs::write(&local, &payload).expect("手元に書けない");

    engine
        .ensure_dir(Actor::Human, "/home/probe/upload/release")
        .await
        .expect("作れない");
    let written = engine
        .upload_file(
            Actor::Human,
            &local,
            "/home/probe/upload/release/artifact.bin",
        )
        .await
        .expect("上げられない");

    assert_eq!(written, payload.len() as u64);
    let back = engine
        .read_file(Actor::Human, "/home/probe/upload/release/artifact.bin")
        .await
        .expect("読み戻せない");
    assert_eq!(back, payload, "上げたものと落としたものが違う");
}

#[tokio::test]
async fn a_missing_local_file_is_reported_as_a_local_problem_not_an_ssh_one() {
    // どちら側で失敗したのかが分からないと、人は直せない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let result = engine
        .upload_file(
            Actor::Human,
            &dir.path().join("no-such-file"),
            "/home/probe/upload/x",
        )
        .await;

    assert!(matches!(result, Err(EngineError::Local(_))), "{result:?}");
}

// --- 鍵の形式（D28） ---------------------------------------------------------

/// 使い捨てのテスト鍵から、パスフレーズ付きの PPK を作る。
///
/// **本番の鍵は使いません。**`tools/test-server/.key` は毎回捨てられる鍵で、
/// リポジトリにも入っていません。`puttygen` が無ければ `None`。
fn disposable_ppk(dir: &tempfile::TempDir, passphrase: &str) -> Option<PathBuf> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/test-server/.key")
        .canonicalize()
        .ok()?;

    let pass_file = dir.path().join("pass.txt");
    std::fs::write(&pass_file, passphrase).ok()?;
    let ppk = dir.path().join("disposable.ppk");

    let done = std::process::Command::new("puttygen")
        .arg(&source)
        .args(["-O", "private", "--new-passphrase"])
        .arg(&pass_file)
        .arg("-o")
        .arg(&ppk)
        .output()
        .ok()?;

    // パスフレーズを書いた一時ファイルは、**使い終わったらすぐ消す。**
    let _ = std::fs::remove_file(&pass_file);
    done.status.success().then_some(ppk)
}

/// 鍵のパスを書いた接続一覧。
async fn registry_with_key(dir: &tempfile::TempDir, key: &Path) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
         fingerprint = \"{}\"\nkey_path = \"{}\"\n",
        known_fingerprint().await,
        toml_string(key)
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    path
}

#[tokio::test]
async fn a_putty_key_connects_without_being_converted_first() {
    // **これが D28 の主張そのものです。**`.ppk` のまま繋がる。
    // puttygen も ssh-add も要らない（人が鍵の形式を意識しない）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };

    let engine = engine_at(registry_with_key(&dir, &ppk).await);
    let opened = engine
        .connect(Actor::Human, "local", Some("sshboard-test-pass".into()))
        .await
        .expect("PPK のまま繋がらない");

    assert_eq!(opened.id, "local");
    // 本当に使える状態か、1 回サーバーへ触って確かめる。
    engine
        .list_dir(Actor::Human, "/home/probe")
        .await
        .expect("繋がったのに読めない");
}

#[tokio::test]
async fn an_encrypted_putty_key_is_never_tried_without_its_passphrase() {
    // 黙って認証へ行くと「鍵が違います」としか出ず、人は直しようがない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };

    let engine = engine_at(registry_with_key(&dir, &ppk).await);
    let result = engine.connect(Actor::Human, "local", None).await;

    assert!(
        matches!(result, Err(EngineError::PassphraseNeeded { .. })),
        "{:?}",
        result.map(|open| open.id)
    );
}

/// 指紋を書かない接続一覧。**初見のホストとして弾かせるため。**
async fn registry_with_key_unpinned(dir: &tempfile::TempDir, key: &Path) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\nkey_path = \"{}\"\n",
        toml_string(key)
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    path
}

#[tokio::test]
async fn the_passphrase_question_is_taken_down_when_the_host_key_becomes_the_blocker() {
    // **「気づく口」が気づけない**（Issue #24）。
    //
    // 実機の報告:
    //
    // > 初めて繋ぐホストで `host-key` で止まっていたのですが、
    // > このとき `pending_status` は **`waitingForPassphrase` を返し続けていました**
    //
    // 立てる所と畳む所の間に**早期 return が 6 つ**あり、
    // 畳むのは**完全に成功した経路の末尾だけ**でした。
    // **ホスト鍵で弾かれると、パスフレーズ待ちのまま残ります。**
    //
    // 人は指紋を確かめる画面を見ているのに、AI は
    // **「まだパスフレーズ待ちです。画面に入れてください」と言い続けます。**
    // **無いより悪い**とはこのことです。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };
    let engine = engine_at(registry_with_key_unpinned(&dir, &ppk).await);

    // 1. AI が繋ごうとして、パスフレーズで止まる（**ここで問いが立ちます**）
    let stopped = engine.connect(Actor::Ai, "local", None).await;
    assert!(
        matches!(stopped, Err(EngineError::PassphraseNeeded { .. })),
        "パスフレーズで止まっていない: {:?}",
        stopped.map(|open| open.id)
    );
    assert_eq!(
        engine.passphrase_request().as_deref(),
        Some("local"),
        "問いが立っていない"
    );

    // 2. 人が入れる。**今度はホスト鍵で弾かれます**（指紋を書いていないので）
    let refused = engine
        .connect(Actor::Human, "local", Some("sshboard-test-pass".into()))
        .await;
    assert!(
        matches!(refused, Err(EngineError::UntrustedHost { .. })),
        "ホスト鍵で弾かれていない: {:?}",
        refused.map(|open| open.id)
    );

    // 3. **パスフレーズはもう待っていません。**待っているのはホスト鍵です。
    assert_eq!(
        engine.passphrase_request(),
        None,
        "**パスフレーズ待ちのまま残っている**（Issue #24）"
    );
}

#[tokio::test]
async fn what_the_person_must_answer_next_is_the_host_key_and_it_can_be_said_so() {
    // **型に無いものは、言えません**（Issue #24 の 2 つ目の根）。
    //
    // > ホスト鍵の確認待ちを表現できません
    //
    // 畳むだけでは足りません。**畳んだあと「では何を待っているのか」**が
    // 返らないと、AI は今度は「待ちは無い」と言って、やはり間違えます。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };
    let engine = engine_at(registry_with_key_unpinned(&dir, &ppk).await);

    let _ = engine
        .connect(Actor::Human, "local", Some("sshboard-test-pass".into()))
        .await;

    let waiting = engine
        .host_key_request()
        .expect("ホスト鍵待ちが立っていない");
    assert_eq!(waiting.id, "local");
    assert!(
        waiting.fingerprint.starts_with("SHA256:"),
        "人が突き合わせる指紋が入っていない: {waiting:?}"
    );
}

#[tokio::test]
async fn connecting_for_real_takes_every_question_down() {
    // **通ったら、待ちは 1 つも残らない。**ここが崩れると #24 に戻ります。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };
    let engine = engine_at(registry_with_key(&dir, &ppk).await);

    // AI が止まって問いが立つ → 人が入れて繋がる
    let _ = engine.connect(Actor::Ai, "local", None).await;
    assert!(engine.passphrase_request().is_some(), "問いが立っていない");

    engine
        .connect(Actor::Human, "local", Some("sshboard-test-pass".into()))
        .await
        .expect("繋がらない");

    assert_eq!(
        engine.passphrase_request(),
        None,
        "パスフレーズ待ちが残っている"
    );
    assert!(
        engine.host_key_request().is_none(),
        "ホスト鍵待ちが残っている"
    );
}

#[tokio::test]
async fn a_question_is_never_raised_for_something_that_is_already_connected() {
    // **Issue #24 の 1 つ目**（認証が通ったのに待ちのまま）。
    //
    // 読むだけでは辻褄が合わず、**競合**だと分かりました ——
    // AI の `connect` が飛んでいる間に人が繋ぎ終わると、
    // **人が畳んだ後に、AI が立て直します。**
    //
    // 競合そのものは狙って起こせないので、**同じ終わり方**を見ます ——
    // **すでに繋がっている接続について、問いが立たないこと。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let Some(ppk) = disposable_ppk(&dir, "sshboard-test-pass") else {
        println!("puttygen がありません（想定内・飛ばします）");
        return;
    };
    let engine = engine_at(registry_with_key(&dir, &ppk).await);

    // 人が繋ぎ終わっている。
    engine
        .connect(Actor::Human, "local", Some("sshboard-test-pass".into()))
        .await
        .expect("繋がらない");
    assert_eq!(engine.passphrase_request(), None);

    // そのあと AI が呼ぶ。**繋がっているので、問いを立ててはいけません。**
    let _ = engine.connect(Actor::Ai, "local", None).await;

    assert_eq!(
        engine.passphrase_request(),
        None,
        "**繋がっているのにパスフレーズ待ちが立っている**（Issue #24）"
    );
}

// --- ダウンロード（サーバー → 手元） -----------------------------------------

#[tokio::test]
async fn a_remote_file_is_downloaded_byte_for_byte() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    // **自分で足りるようにする。**以前はここが無く、`/home/probe/upload` を
    // 作る別のテストが先に走ったときだけ通っていました。
    // **建てたばかりのサーバーでは落ちます** — 実際に落ちました（Issue #10 の検証中）。
    // 並列で走るので、順番は保証されません。
    engine
        .ensure_dir(Actor::Human, "/home/probe/upload")
        .await
        .expect("置き場を作れない");

    // **文字コードを決めない**（`read_file` と同じ立場）。
    // EUC-JP のログは実在するので、落とした先で化けていては使えない。
    let payload: Vec<u8> = b"\x00\xff\r\n\xa4\xa2\xa4\xa4".to_vec();
    let remote = "/home/probe/upload/download-me.bin";
    engine
        .upload_bytes(Actor::Human, remote, &payload)
        .await
        .expect("置けない");

    let local = dir.path().join("came-back.bin");
    let bytes = engine
        .download_file(Actor::Human, remote, &local, OnConflict::Refuse)
        .await
        .expect("落とせない");

    assert_eq!(bytes, payload.len() as u64);
    assert_eq!(
        std::fs::read(&local).expect("手元に無い"),
        payload,
        "落としたものが元と違う"
    );
}

#[tokio::test]
async fn a_second_download_is_refused_unless_overwriting_was_chosen() {
    // **人の手元を黙って壊さない。**繋がっていても、そこは変わらない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    // **自分で足りるようにする**（上と同じ理由）。
    engine
        .ensure_dir(Actor::Human, "/home/probe/upload")
        .await
        .expect("置き場を作れない");

    let remote = "/home/probe/upload/twice.txt";
    engine
        .upload_bytes(Actor::Human, remote, b"server")
        .await
        .expect("置けない");

    let local = dir.path().join("twice.txt");
    std::fs::write(&local, b"local").expect("手元に書けない");

    let refused = engine
        .download_file(Actor::Human, remote, &local, OnConflict::Refuse)
        .await;
    assert!(matches!(refused, Err(EngineError::Local(_))), "{refused:?}");
    assert_eq!(std::fs::read(&local).expect("読めない"), b"local");

    engine
        .download_file(Actor::Human, remote, &local, OnConflict::Overwrite)
        .await
        .expect("上書きを頼んだのに落とせない");
    assert_eq!(std::fs::read(&local).expect("読めない"), b"server");
}

#[tokio::test]
async fn downloading_something_that_is_not_there_leaves_nothing_behind() {
    // **失敗したのに 0 バイトのファイルが残る**のが一番たちが悪い。
    // 落ちてきたと思って、そのまま次の作業へ進んでしまう。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let local = dir.path().join("never-arrives.bin");
    let result = engine
        .download_file(
            Actor::Human,
            "/home/probe/upload/no-such-file-at-all",
            &local,
            OnConflict::Refuse,
        )
        .await;

    assert!(result.is_err(), "無いものが落ちてきた");
    assert!(
        !local.exists(),
        "落ちなかったのに手元にファイルが残っている"
    );
}

// --- 複数の接続（D25） -------------------------------------------------------

#[tokio::test]
async fn several_connections_stay_open_at_once_and_all_of_them_are_listed() {
    // **切らずに次へ移れること**が要（D25）。1 本ずつ切って繋ぎ直す道具は使われない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);

    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("1 本目");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("2 本目");

    let open = engine.open_connections().await;
    assert_eq!(
        open.len(),
        2,
        "**開いたものが一覧に出ていない**（裏に持っている）"
    );
    let ids: Vec<_> = open.iter().map(|o| o.id.as_str()).collect();
    assert!(ids.contains(&"first") && ids.contains(&"second"));
}

#[tokio::test]
async fn opening_a_second_connection_points_operations_at_it() {
    // **開いたのに何も向いていない、を作らない。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);

    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("1 本目");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("2 本目");

    assert_eq!(engine.active().await.map(|o| o.id), Some("second".into()));

    // 戻れること。**タブを押す操作。**
    engine.focus("first").await.expect("戻れない");
    assert_eq!(engine.active().await.map(|o| o.id), Some("first".into()));
}

#[tokio::test]
async fn closing_the_focused_connection_moves_the_focus_to_one_that_is_still_open() {
    // 宛先が空のまま接続だけ開いている、という読めない状態を作らない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("1 本目");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("2 本目");

    engine.disconnect(Actor::Human, Some("second")).await;

    assert_eq!(engine.open_connections().await.len(), 1);
    assert_eq!(
        engine.active().await.map(|o| o.id),
        Some("first".into()),
        "宛先が空のまま接続が残っている"
    );
}

#[tokio::test]
async fn focusing_something_that_is_not_open_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));

    // **`NotConnected` とは分けます**（Issue #8）。
    //
    // 実機から報告された赤帯の文言は `NotConnected` の表示文でしたが、
    // **同じ文言を返す道が 2 本**あり（宛先が決まっていない／押したタブが
    // 開いていない）、**画面写真からどちらか判別できませんでした。**
    // 分けたので、次に踏まれたら文言で確定します。
    assert!(matches!(
        engine.focus("nothing-here").await,
        Err(EngineError::NotOpen { .. })
    ));
}

#[tokio::test]
async fn operations_follow_the_focus_rather_than_the_most_recent_connection() {
    // **タブを押したら、その相手に効く。**ここがずれると、
    // 本番へ送るつもりで開発へ送る事故になる。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("1 本目");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("2 本目");

    engine.focus("first").await.expect("戻れない");
    // 宛先が生きていれば、そこへ操作が通る。
    let listed = engine
        .list_dir(Actor::Human, "/home/probe")
        .await
        .expect("宛先へ操作が通らない");
    assert!(!listed.is_empty());
}

// --- コマンドを打つ経路 --------------------------------------------------------

#[tokio::test]
async fn a_command_runs_through_the_engine_and_comes_back_whole() {
    // `Engine::exec` は**エンジン層のテストが 1 本も無かった**（SSH 層にはあった）。
    // 端末（D29）はこの経路の上に載るので、ここを押さえておく。
    //
    // **当たり障りのないコマンドだけを打つ。**サーバーの状態を変えない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    for command in ["cal", "date", "id -un", "df -h /"] {
        let ran = engine
            .exec(Actor::Human, command)
            .await
            .unwrap_or_else(|error| panic!("{command} が打てない: {error}"));
        println!("--- $ {command} ---\n{}", ran.out);
        if !ran.err.trim().is_empty() {
            println!("--- $ {command} (stderr) ---\n{}", ran.err);
        }
        assert!(ran.succeeded(), "{command} が失敗した: {ran:?}");
        assert!(!ran.out.trim().is_empty(), "{command} が何も返さない");
    }
}

// --- 権限を上げて root 領域を読む（D48 / Issue #19） ---------------------------

/// **パスワードを聞かれる `sudo` を持った利用者**で登録する。
///
/// 実機の状態がこれでした ——
///
/// ```text
/// $ sudo -n true
/// sudo: パスワードが必要です
/// ```
///
/// **`sudoers` の道が閉じているサーバー**です。テスト用サーバーの `pw` に
/// `NOPASSWD` **無し**の sudo を与えて、同じ状態を作ってあります。
async fn registry_that_asks(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"sudoer\"\nname = \"Asks for a password\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"pw\"\n\
         fingerprint = \"{}\"\nbecome = \"ask\"\n",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    path
}

/// **root しか読めないログ**を読む操作を、人が書いておく。
fn operations_reading_a_root_only_log(dir: &tempfile::TempDir) {
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"read-maillog\"\n\
         run = \"sudo cat /var/log/maillog\"\n\
         description = \"root しか読めないログを読む\"\nmax_per_hour = 5\n",
    )
    .expect("一覧を書けない");
}

/// テスト用サーバーの `pw` のパスワード。**使い捨てのコンテナのものです。**
/// 製品にも実機にも一切関係しません（`tools/test-server/Dockerfile` に在ります）。
const PW_PASSWORD: &str = "sshboard-test-password";

#[tokio::test]
async fn a_root_only_log_can_be_read_once_the_person_types_the_password() {
    // **#19 が問うているのはこれです。**
    //
    // > `operations.toml` は「**どのコマンドを走らせてよいか**」を解きますが、
    // > 「**どうやって権限を得るか**」は解いていません
    //
    // > **AI 側から root 領域を読む道が、現時点でゼロです。**
    //
    // `/var/log/maillog` は `root:root 600`。**実機の `/var/log/maillog` と同じ状態**で、
    // ログインした利用者では 1 バイトも読めません。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    operations_reading_a_root_only_log(&dir);
    let engine = engine_at(registry_that_asks(&dir).await);
    engine
        .connect(Actor::Human, "sudoer", Some(PW_PASSWORD.into()))
        .await
        .expect("繋がらない");

    // **まず読めないことを確かめる。**これが直したい状態です。
    let blind = engine
        .exec(Actor::Ai, "cat /var/log/maillog")
        .await
        .expect("コマンドが打てない");
    assert!(
        !blind.succeeded(),
        "**root しか読めないはずのログが素で読めている**: {blind:?}"
    );

    // 1. AI が呼ぶ。**人に尋ねて、そこで止まる。**
    let stopped = engine.run_operation(Actor::Ai, "read-maillog").await;
    assert!(
        matches!(stopped, Err(EngineError::OperationApprovalNeeded { .. })),
        "承認なしで走ろうとしている: {stopped:?}"
    );

    // 2. 画面へ出る問い。**打つものがそのまま載り、パスワードを聞くと分かる。**
    let asked = engine.operation_request().expect("問いが立っていない");
    assert_eq!(asked.id, "read-maillog");
    assert_eq!(
        asked.runs, "sudo -S -p '' cat /var/log/maillog",
        "**当てはめる前を見せている**（人は `-S` が付くことを知らないまま聞かれる）"
    );
    assert!(asked.needs_secret, "パスワードを聞くと分かっていない");

    // 3. 人がその場で入れる。**保存しません。**
    engine
        .answer_operation(Actor::Human, true, Some(PW_PASSWORD.into()))
        .await
        .expect("人が許せない");

    // 4. **読めます。**
    let ran = engine
        .run_operation(Actor::Ai, "read-maillog")
        .await
        .expect("走らない");
    assert!(
        ran.succeeded(),
        "**root 領域へ届いていない**: {ran:?}（stderr: {})",
        ran.err
    );
    assert!(
        ran.out.contains("postfix/smtpd"),
        "中身が返っていない: {ran:?}"
    );

    // 5. **「渡した」が記録に残る**（2026-09-25）。
    //
    // **これが無いと、「届かなかった」と「通らなかった」が区別できません。**
    // `sudo -S` は 1 回目が通らないと**もう一度読みに行き**、閉じた入力で
    // EOF に当たるので、**空を食わせても違う字を食わせても同じ 3 行**が返ります。
    // 実機でこれに 1 往復まるごと使いました。
    //
    // **長さは書きません。**診断ログは人が issue へそのまま貼る前提の物なので、
    // 書くと**パスワードの長さが公開の場へ出ます。**
    let said = engine
        .diagnostics()
        .recent(50)
        .into_iter()
        .map(|event| event.message)
        .collect::<Vec<_>>();
    assert!(
        said.iter()
            .any(|line| line == "read-maillog へ秘密を渡しました"),
        "**渡したことが記録に残っていない**: {said:?}"
    );
    assert!(
        !said.iter().any(|line| line.contains(PW_PASSWORD)),
        "**入れたものが記録へ流れています**: {said:?}"
    );

    // 6. **使い切り。**もう一度呼んだら、また尋ねる。
    let again = engine.run_operation(Actor::Ai, "read-maillog").await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "**秘密が残っている**: {again:?}"
    );

    // 7. **空で渡ったときは、そう言う。**
    //
    // 画面は空で押させない作りですが、**engine は画面だけの入口ではありません**
    // （MCP・将来の口）。**ここで黙ると、人は sudo の返事だけを見て
    // 「パスワードが違う」と読みます。**
    engine
        .answer_operation(Actor::Human, true, Some(String::new()))
        .await
        .expect("人が許せない");
    let _ = engine.run_operation(Actor::Ai, "read-maillog").await;
    let said = engine
        .diagnostics()
        .recent(20)
        .into_iter()
        .map(|event| event.message)
        .collect::<Vec<_>>();
    assert!(
        said.iter()
            .any(|line| line.contains("read-maillog へ渡す秘密が空でした")),
        "**空で渡ったことが記録に残っていない**: {said:?}"
    );
}

#[tokio::test]
async fn without_the_password_it_fails_instead_of_hanging() {
    // **`sudo -S` に標準入力を渡さないと、返ってきません**（exec に端末はありません）。
    // 空で閉じれば、その場で落ちて人に伝わります。
    // **返ってこない**のがいちばん困る壊れ方なので、ここを見張ります。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    operations_reading_a_root_only_log(&dir);
    let engine = engine_at(registry_that_asks(&dir).await);
    engine
        .connect(Actor::Human, "sudoer", Some(PW_PASSWORD.into()))
        .await
        .expect("繋がらない");

    let _ = engine.run_operation(Actor::Ai, "read-maillog").await;
    // **許すが、何も入れない。**人が空のまま［許可］を押した状態です。
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");

    let ran = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        engine.run_operation(Actor::Ai, "read-maillog"),
    )
    .await
    .expect("**返ってきません**（標準入力を閉じていない）")
    .expect("コマンドが打てない");

    assert!(!ran.succeeded(), "パスワード無しで通っている: {ran:?}");
    assert!(
        !ran.out.contains("postfix/smtpd"),
        "**読めてしまっている**: {ran:?}"
    );
}

#[tokio::test]
async fn the_password_never_reaches_the_screen() {
    // **端末の面（D41）へ流れたら、画面にも巻き戻しにも残ります。**
    // 出てよいのは `$ sudo -S -p '' …` までです。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    operations_reading_a_root_only_log(&dir);
    let engine = engine_at(registry_that_asks(&dir).await);
    engine
        .connect(Actor::Human, "sudoer", Some(PW_PASSWORD.into()))
        .await
        .expect("繋がらない");

    let mut watching = engine.stream().await.subscribe_raw();

    let _ = engine.run_operation(Actor::Ai, "read-maillog").await;
    engine
        .answer_operation(Actor::Human, true, Some(PW_PASSWORD.into()))
        .await
        .expect("人が許せない");
    engine
        .run_operation(Actor::Ai, "read-maillog")
        .await
        .expect("走らない");

    // 流れてきたものを全部集める。
    let mut shown = String::new();
    while let Ok(Ok(chunk)) =
        tokio::time::timeout(std::time::Duration::from_millis(300), watching.recv()).await
    {
        shown.push_str(&String::from_utf8_lossy(&chunk));
    }

    assert!(
        shown.contains("sudo -S -p ''"),
        "打ったものが画面に出ていない: {shown:?}"
    );
    assert!(
        !shown.contains(PW_PASSWORD),
        "**パスワードが画面へ出ている**: {shown:?}"
    );
}

// --- 端末のロックと停止（D29） -------------------------------------------------

async fn engine_connected(dir: &tempfile::TempDir) -> Engine {
    let engine = engine_at(registry(dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    engine
}

#[tokio::test]
async fn only_the_side_holding_the_console_can_type_into_it() {
    // **同時に触れるのは 1 人**（D29）。
    // 人と AI が交互に打つと、**どちらの意図でもない文字列**がシェルへ入る。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Human));

    let refused = engine.console_type(Actor::Ai, None, b"echo nope\n").await;
    assert!(
        matches!(refused, Err(EngineError::ConsoleHeldByOther { .. })),
        "**握っていない側が打ててしまう**: {refused:?}"
    );

    engine
        .console_type(Actor::Human, None, b"echo mine\n")
        .await
        .expect("握っている側が打てない");
}

#[tokio::test]
async fn a_person_can_always_take_the_console_back() {
    // **人の解除が常に勝つ**（D29）。AI が握ったまま離さない状態を作らない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    ai_console_open(&engine).await;

    // AI が握っていても、人は取り返せる。
    engine
        .console_take(Actor::Human, None)
        .await
        .expect("取り返せない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Human));
    engine
        .console_type(Actor::Human, None, b"echo taken\n")
        .await
        .expect("取り返したのに打てない");

    // **逆は勝たない。**AI は人から奪えない。
    // **D42 以降、AI にできるのは「頼む」ことだけ**です（人が答えるまで握れません）。
    let refused = engine.console_take(Actor::Ai, None).await;
    assert!(
        matches!(refused, Err(EngineError::ConsoleApprovalNeeded)),
        "**AI が人から奪えてしまう**: {refused:?}"
    );
    assert_eq!(
        engine.console_holder_active().await,
        Some(Actor::Human),
        "頼んだだけで握りが動いている"
    );
}

#[tokio::test]
async fn stopping_the_console_always_works_and_frees_it() {
    // **止まらない停止ボタンは、無い方がまし**（D29）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    ai_console_open(&engine).await;
    let _ = engine.console_stop(Actor::Human, None).await;
    assert_eq!(
        engine.console_holder_active().await,
        None,
        "止めたのに握られたまま"
    );

    // 止めたあとは、誰でも開き直せる。**止めたら二度と使えない、にしない。**
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("止めたあとに開けない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Human));
    let _ = engine.console_stop(Actor::Human, None).await;
}

#[tokio::test]
async fn a_console_says_which_connection_it_belongs_to() {
    // **一番危ない食い違い。**サーバー A で端末を開き、タブで B へ切り替えて打つと、
    // 打鍵は A のシェルへ行く。**画面は B を向いているのに。**
    //
    // 端末が「どの接続のものか」を覚えていないと、人も AI も気づけない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("繋がらない");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("繋がらない");

    // いまの宛先は second。**first を宛先にしてから端末を開く。**
    engine.focus("first").await.expect("向けられない");
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    assert_eq!(
        engine.console_connection().await.as_deref(),
        Some("first"),
        "端末がどの接続のものか覚えていない"
    );

    // タブを second へ移す。**second にはまだ端末が無い**ので、何も指しません。
    //
    // **ここが一番危ない食い違いの出口でした。**以前は端末が全体で 1 本だったので、
    // 「画面は second、打鍵は first のシェルへ」が起こり得ました。
    // 接続ごとに 1 本（D60）にしたので、**宛先に端末が無ければ打てません**
    // （`console_type` は `ConsoleNotOpen` を返します）。
    engine.focus("second").await.expect("向けられない");
    assert_eq!(
        engine.console_connection().await,
        None,
        "端末が無い接続なのに、別の接続の端末を指してしまった"
    );
    assert!(
        matches!(
            engine.console_type(Actor::Human, None, b"echo x\n").await,
            Err(EngineError::ConsoleNotOpen)
        ),
        "端末が無い宛先で打ててしまった（別の接続のシェルへ行く）"
    );

    // **second でも開ける**（D60・2026-10-02）。
    //
    // 以前はここで断っていました（`ConsoleOnOtherConnection`）。
    // **端末が全体で 1 本**だったためです。実運用はこうでした ——
    //
    // > レッツエンクリプトで、マルチドメインで、**３台同時に延長申請とか作業するから、
    // > テラターム最低２画面はいつも開いている**
    //
    // **接続ごとに 1 本**持てるようにしました。
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("別の接続で開けない");
    assert_eq!(engine.console_connection().await.as_deref(), Some("second"));

    // **first の端末は生きたまま。**second を開いても落ちない。
    engine.focus("first").await.expect("向けられない");
    assert_eq!(
        engine.console_connection().await.as_deref(),
        Some("first"),
        "second を開いたら first の端末が消えた"
    );

    // **2 本とも一覧に出る。**
    let open = engine.console_list().await;
    assert_eq!(open.len(), 2, "開いている端末が 2 本に見えない: {open:?}");
    assert!(open.iter().any(|held| held.connection == "first"));
    assert!(open.iter().any(|held| held.connection == "second"));

    // 片方を止めても、もう片方は残る。
    let _ = engine.console_stop(Actor::Human, None).await;
    assert_eq!(engine.console_list().await.len(), 1, "両方止まってしまった");
    engine.focus("second").await.expect("向けられない");
    assert_eq!(engine.console_connection().await.as_deref(), Some("second"));
    let _ = engine.console_stop(Actor::Human, None).await;
    assert!(engine.console_list().await.is_empty());
}

/// 移動しても宛先が落ちないこと（Issue #8）。
///
/// > ファイル画面で移動すると接続先の表示が消え、繋がっているのに
/// > 「まだ繋がっていません」と出続ける
///
/// **`list_dir` は `active` が要ります。**移動のたびに呼ぶので、
/// ここが落ちると画面が「繋がっていない」に見えます。
#[tokio::test]
async fn moving_around_does_not_lose_the_active_session() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    // `up.sh` が作る使い捨ての鍵。**実機の鍵とは無関係。**
    let key = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/test-server/.key"
    ));
    if !key.exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }
    let engine = engine_at(registry_with_key(&dir, &key).await);

    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    // **何度も移動する。**1 回目は通って 2 回目で落ちる、を捕まえるため。
    for path in [".", "app", "app/logs", ".", "app"] {
        engine
            .list_dir(Actor::Human, path)
            .await
            .unwrap_or_else(|error| panic!("{path} を読めない: {error}"));
        assert!(
            engine.active().await.is_some(),
            "{path} を読んだあと、宛先が落ちている"
        );
    }
}

#[tokio::test]
async fn what_a_purpose_built_tool_runs_shows_up_on_the_screen() {
    // **実機の指摘**（Issue #14 の 2 つ目）:
    //
    // > 用途別ツールは実際にサーバーでコマンドを走らせているので、
    // > **端末に出ないほうが不自然**です
    //
    // `exec` は共有している出力へ 1 バイトも流しておらず、
    // **AI がサーバーで何を見たのかを、人は追えません**でした。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    // **画面の側で待ち受けてから走らせる。**
    let mut watching = engine.stream().await.subscribe_raw();

    let ran = engine
        .runtime_versions(Actor::Ai)
        .await
        .expect("用途別ツールが走らない");

    // 画面へ届いた分を集める。**打ったものと、返ってきたものの両方。**
    let mut shown = String::new();
    while let Ok(chunk) = watching.try_recv() {
        shown.push_str(&String::from_utf8_lossy(&chunk));
    }

    assert!(
        shown.contains('$'),
        "**打ったコマンドが画面に出ていない。**\
         人は AI が何を走らせたのか追えません:\n{shown}"
    );
    assert!(
        !ran.out.is_empty() && shown.contains(ran.out.lines().next().unwrap_or("")),
        "**返ってきたものが画面に出ていない**:\n{shown}"
    );
}

#[tokio::test]
async fn handing_the_console_over_keeps_the_same_shell() {
    // **実機の指摘**（Issue #21）—— 握りを渡すと別のシェルが開いていました。
    //
    // > 人が `su -` して root になったあと AI へ渡すと、
    // > **`Last login` が途中で出て、プロンプトが元の利用者に戻る**
    //
    // `su` も、カレントディレクトリも、環境変数も、実行中のジョブも消えます。
    // そして **`read_stream` は 2 本の出力を区切り無しに 1 本に見せます。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    // 人が開いて、下ごしらえをする。
    let first = engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("人が開けない");
    assert_eq!(first, sshboard_engine::ConsoleOpened::Fresh);

    // AI が握る（D42 の承認を通す）。
    let asked = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(asked, Err(EngineError::ConsoleApprovalNeeded)),
        "許可なく握れてしまう: {asked:?}"
    );
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");

    let second = engine
        .console_open(Actor::Ai, None, 80, 24)
        .await
        .expect("許可したのに開けない");

    // **ここが本題。**新しく立てず、受け取ること。
    assert_eq!(
        second,
        sshboard_engine::ConsoleOpened::TookOver,
        "**握りを渡したのに、別のシェルが開いている。**\
         人が `su -` した状態も、カレントディレクトリも消えます"
    );
    assert_eq!(engine.console_holder_active().await, Some(Actor::Ai));
}

/// **断ったことを記録に残す**（Issue #8）。
///
/// `NoTarget`（開いているのに宛先が無い）は記録を残していましたが、
/// **`NotConnected`（1 本も開いていない）は黙って断っていました。**
///
/// そのため実機で「まだ繋がっていません」を踏んでも、
///
/// - **この起動で一度も繋がずにそうなったのか**（＝アプリが立ち上がり直した）
/// - **繋がっていたものが途中で消えたのか**（＝誰かが切った）
///
/// の区別が付きませんでした。**#8 が 2 週間閉じられない理由がここです。**
/// 「黙って断ると、原因が永久に分かりません」は `session()` の注記にある通りで、
/// **片方だけ守られていませんでした。**
#[tokio::test]
async fn being_turned_away_with_nothing_open_leaves_a_line_behind() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let diag = Diagnostics::new();
    let engine = Engine::with_diagnostics(
        Band::new(),
        Arc::new(OutputStream::new()),
        registry_offline(&dir),
        diag.clone(),
    );

    // **1 本も開かずに、宛先の要る操作をする。**
    let refused = engine.list_dir(Actor::Human, ".").await;
    assert!(
        matches!(refused, Err(EngineError::NotConnected)),
        "断り方が違う: {refused:?}"
    );

    let lines: Vec<String> = diag.recent(20).iter().map(|e| e.render()).collect();
    assert!(
        lines.iter().any(|line| line.contains("開いた回数 0")),
        "**断ったのに記録が無い。**この起動で一度も繋いでいないことが、\
         あとから分からない。出ている行: {lines:?}"
    );
}

/// 切られて空になったときは、**誰が切ったか**まで残す（Issue #8）。
///
/// #8 のコメントで消せていない問いが、これです ——
///
/// > **AI 側から何か操作していましたか**（`focus_connection` など、宛先を動かすもの）
///
/// **人に思い出してもらう質問にしない。**記録が答えられます。
#[tokio::test]
async fn after_being_closed_the_line_says_who_closed_it() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let key = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/test-server/.key"
    ));
    if !key.exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }
    let diag = Diagnostics::new();
    let engine = Engine::with_diagnostics(
        Band::new(),
        Arc::new(OutputStream::new()),
        registry_with_key(&dir, &key).await,
        diag.clone(),
    );

    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    // **AI が切る。**実機で疑われているのはこの道。
    engine.disconnect(Actor::Ai, Some("local")).await;

    let refused = engine.list_dir(Actor::Human, ".").await;
    assert!(
        matches!(refused, Err(EngineError::NotConnected)),
        "断り方が違う: {refused:?}"
    );

    let lines: Vec<String> = diag.recent(20).iter().map(|e| e.render()).collect();
    let said = lines
        .iter()
        .find(|line| line.contains("開いた回数"))
        .unwrap_or_else(|| panic!("断りの記録が無い: {lines:?}"));
    assert!(
        said.contains("local") && said.contains("AI"),
        "**誰が切ったかが残っていない。**出ている行: {said}"
    );
}

/// **人が、聞かれたホスト鍵を承認できること**（Issue #26）。
///
/// 実機の報告（0.1.13 / Windows）——
///
/// > 赤帯に `[object Object]` とだけ表示され、［承認］［拒否］が描画されない
/// > **アプリは人の答えを待ち続けるが、人には答える手段が無い**
///
/// **#24 で「ホスト鍵待ちを型で表せるようにした」とき、
/// 実行体と MCP だけ直して、人が答える口を作っていませんでした。**
///
/// ```text
/// host_key_request()      問いを見る    … 在った
/// clear_questions_for()   問いを畳む    … 在った
/// **承認する**            指紋を書き戻す … **無かった**
/// ```
///
/// **見えるのに答えられない**のは、**見えないより悪い**です ——
/// 人は「反応しない」と読み、同じ操作を繰り返します（実際そうなりました）。
#[tokio::test]
async fn a_human_can_trust_the_host_key_they_were_asked_about() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let key = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/test-server/.key"
    ));
    if !key.exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }
    // **指紋を書いていない一覧**（初めて見るホスト）。
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        format!(
            "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local\"\n\
             host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
             key_path = \"{}\"\n",
            key.display()
        ),
    )
    .expect("接続一覧を書けない");

    let engine = engine_at(path.clone());

    // 1 回目は断られ、**問いが立つ。**
    let refused = engine.connect(Actor::Human, "local", None).await;
    assert!(
        matches!(refused, Err(EngineError::UntrustedHost { .. })),
        "初見のホストを通している: {refused:?}"
    );
    let asked = engine.host_key_request().expect("問いが立っていない");
    assert_eq!(asked.id, "local");
    assert!(asked.expected.is_none(), "初回なのに登録済みが在る");

    // **人が承認する。**ここが無かった。
    engine
        .trust_host_key(Actor::Human, &asked.id)
        .await
        .expect("承認できない");

    // **一覧へ書き戻っていること。**次から聞かれない、の根拠。
    let saved = sshboard_connections::Connections::load_or_empty(&path).expect("読めない");
    assert_eq!(
        saved.get("local").and_then(|one| one.fingerprint.clone()),
        Some(asked.fingerprint.clone()),
        "承認したのに指紋が保存されていない"
    );

    // **問いは畳まれていること。**残ると「まだ待っている」と言い続ける。
    assert!(engine.host_key_request().is_none(), "問いが残っている");

    // 2 回目は通る。
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("承認したのに繋がらない");
}

/// **人が答えるまで待てること**（2026-09-24・運用者の指摘）。
///
/// > **押した時点であなたが検知できないということでしょう。
/// > ずーっと前から指摘しています。**
///
/// **そのとおりでした。**`pending_status` は**聞く**ことしかできません ——
/// **押された瞬間に AI へ何かが届くわけではない**ので、毎回こうなります。
///
/// ```text
/// AI「押してください」→ 人が押す → **AI は知らない** → 人「押しました」→ AI が確かめる
/// ```
///
/// **その「押しました」は、人が AI の目の代わりをしている**ということです。
///
/// **待てる口が在れば、往復が消えます。**
///
/// ```text
/// AI「押してください」＋ **待つ** → 人が押す → **その場で AI が動き出す**
/// ```
///
/// **一方通行だったものを、双方向にする。**これは #17（出先から依頼したい）とも
/// 同じ穴で、**人が押すまで AI が止まる**のと**押しても AI に届かない**のは、
/// 同じ片道の裏表です。
#[tokio::test]
async fn the_agent_can_wait_for_the_human_instead_of_asking_again() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = std::sync::Arc::new(engine_at(registry_offline(&dir)));

    // **何も立たないまま上限が来たら、nothingPending で返る。**
    // （2026-12-07 から、立っていなくても上限までは待ちます。上限があるので固まりません。）
    let nothing = engine
        .wait_for_answer(std::time::Duration::from_millis(200))
        .await;
    assert!(
        matches!(nothing, sshboard_engine::Answered::NothingPending),
        "問いが無いのに待っている: {nothing:?}"
    );

    // **AI が端末を頼む → 問いが立つ。**
    //
    // 接続を名前で指します（D60）。**繋がっていなくても問いは立ちます** ——
    // D42 の要点は「AI が触りたがっていることを人が知る」で、
    // それは繋がっているかとは別の話です。
    let asked = engine
        .console_open(Actor::Ai, Some("nowhere"), 80, 24)
        .await;
    assert!(
        matches!(asked, Err(EngineError::ConsoleApprovalNeeded)),
        "許可なく開けてしまう: {asked:?}"
    );

    // **待っている間に、人が答える。**
    let waiting = {
        let engine = std::sync::Arc::clone(&engine);
        tokio::spawn(async move {
            engine
                .wait_for_answer(std::time::Duration::from_secs(10))
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let _ = engine.console_answer(Actor::Human, false).await;

    let answered = waiting.await.expect("待っている側が落ちた");
    assert!(
        matches!(answered, sshboard_engine::Answered::Answered { .. }),
        "**人が答えたのに、待っている側へ届いていない**: {answered:?}"
    );

    // **時間切れは、答えとは別物。**
    // 同じ顔にすると、AI は「断られた」と「まだ答えていない」を取り違えます。
    let asked = engine
        .console_open(Actor::Ai, Some("nowhere"), 80, 24)
        .await;
    assert!(matches!(asked, Err(EngineError::ConsoleApprovalNeeded)));
    let timed_out = engine
        .wait_for_answer(std::time::Duration::from_millis(300))
        .await;
    assert!(
        matches!(timed_out, sshboard_engine::Answered::StillWaiting { .. }),
        "時間切れが答えと同じ顔をしている: {timed_out:?}"
    );
}

#[tokio::test]
async fn once_the_person_takes_the_console_back_the_agent_must_ask_again() {
    // **人が取り返したあとに、AI が黙って開き直せてはいけない**（D29・人は常に勝つ）。
    //
    // 2026-10-02 に、端末を接続ごとに持つようにしたとき（D60）、
    // 許可の置き場を端末の中（握り）から外へ出しました。
    // **外へ出した許可を落とし忘れると、取り返した 1 秒後に AI が戻ってきます。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    ai_console_open(&engine).await;

    // 人が取り返す。
    engine
        .console_take(Actor::Human, None)
        .await
        .expect("人が取り返せない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Human));

    // **AI は、もう一度頼むところから。**
    let again = engine.console_type(Actor::Ai, None, b"echo x\n").await;
    assert!(
        matches!(again, Err(EngineError::ConsoleHeldByOther { .. })),
        "取り返したのに AI が打てた: {again:?}"
    );
    let reopen = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(reopen, Err(EngineError::ConsoleApprovalNeeded)),
        "取り返したのに AI が頼まず開き直せた: {reopen:?}"
    );
    assert_eq!(
        engine.console_holder_active().await,
        Some(Actor::Human),
        "人の握りが外れた"
    );
    let _ = engine.console_stop(Actor::Human, None).await;
}

#[tokio::test]
async fn an_approval_only_opens_the_console_it_was_asked_for() {
    // **人が答えるまでに宛先が動くことがあります。**
    // そのとき、人が見て許したのは「頼まれた接続」で、**いまの宛先ではありません。**
    //
    // 許可を「いまの宛先」へ当てると、**人が許していない接続の端末が AI へ渡ります。**
    // 接続ごとに端末を持つようにした（D60）時点から起こり得ます。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("繋がらない");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("繋がらない");

    // AI は first について頼む。
    engine.focus("first").await.expect("向けられない");
    let asked = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(matches!(asked, Err(EngineError::ConsoleApprovalNeeded)));

    // 人が答える前に、宛先が second へ動いた。
    engine.focus("second").await.expect("向けられない");
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");

    // **second は許されていない。**
    let wrong = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(wrong, Err(EngineError::ConsoleApprovalNeeded)),
        "頼んでいない接続で開けてしまった: {wrong:?}"
    );

    // **first は許されている。**
    engine.focus("first").await.expect("向けられない");
    engine
        .console_open(Actor::Ai, None, 80, 24)
        .await
        .expect("許可された接続で開けない");
    assert_eq!(engine.console_holder_active().await, Some(Actor::Ai));
    let _ = engine.console_stop(Actor::Human, None).await;
}

#[tokio::test]
async fn the_agent_holds_one_console_while_the_person_holds_many() {
    // **人は何本でも、AI は接続ごとに 1 本**（D60 を 2026-11-17 に改めた）。
    //
    // 本数を縛る理由は本数そのものではなく、
    // **人が「AI がいまどこで打っているか」を 1 つに決められる**ようにするため。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("繋がらない");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("繋がらない");

    // AI が first を握る。
    engine.focus("first").await.expect("向けられない");
    ai_console_open(&engine).await;

    // second でも人は開ける。**AI の 1 本が、人の邪魔をしない。**
    engine.focus("second").await.expect("向けられない");
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("人が 2 本目を開けない");
    assert_eq!(engine.console_list().await.len(), 2);

    // **人が握っている接続は、AI には渡らない**（頼めば人に聞く・奪わない）。
    let second = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(second, Err(EngineError::ConsoleApprovalNeeded)),
        "人が握っている端末を、聞かずに AI が取った: {second:?}"
    );
    let _ = engine.console_answer(Actor::Human, false).await;

    // **一覧には、人が開いた分も含めて全部出る**（AI がここを読みます）。
    let open = engine.console_list().await;
    assert_eq!(open.len(), 2, "{open:?}");
    assert_eq!(
        open.iter()
            .find(|held| held.connection == "first")
            .map(|held| held.holder),
        Some(Actor::Ai)
    );
    assert_eq!(
        open.iter()
            .find(|held| held.connection == "second")
            .map(|held| held.holder),
        Some(Actor::Human)
    );

    let _ = engine.console_stop(Actor::Human, None).await;
    engine.focus("first").await.expect("向けられない");
    let _ = engine.console_stop(Actor::Human, None).await;
}

#[tokio::test]
async fn two_consoles_never_mix_their_output() {
    // **ここが D60 で一番危ない所です。**
    //
    // 端末を接続ごとに持てるようにしても、**出力の口が 1 本のままだと、
    // 2 台のサーバーの出力が区切り無しに 1 本へ混ざります。**
    // 混ざったものは人も AI も読めません。engine.rs には前からこう書いてあります ——
    //
    // > `read_stream` は 2 本の出力を区切り無しに 1 本に見せます。
    // > 「root だと思っていない AI が実は root」の並びがあれば事故になります。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    engine
        .connect(Actor::Human, "first", None)
        .await
        .expect("繋がらない");
    engine
        .connect(Actor::Human, "second", None)
        .await
        .expect("繋がらない");

    // first で端末を開いて、first だけに分かる印を打つ。
    engine.focus("first").await.expect("向けられない");
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    engine
        .console_type(Actor::Human, None, b"echo MARK_FIRST\n")
        .await
        .expect("打てない");

    // second でも端末を開いて、second だけに分かる印を打つ。
    engine.focus("second").await.expect("向けられない");
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    engine
        .console_type(Actor::Human, None, b"echo MARK_SECOND\n")
        .await
        .expect("打てない");

    // シェルが返すのを待つ。**空を成功と読まない**ので、出るまで待ちます。
    for _ in 0..50 {
        let a = engine.stream_for("first").await.plain_tail();
        let b = engine.stream_for("second").await.plain_tail();
        if a.contains("MARK_FIRST") && b.contains("MARK_SECOND") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let first = engine.stream_for("first").await.plain_tail();
    let second = engine.stream_for("second").await.plain_tail();

    assert!(
        first.contains("MARK_FIRST"),
        "first の出力が first へ来ていない: {first:?}"
    );
    assert!(
        second.contains("MARK_SECOND"),
        "second の出力が second へ来ていない: {second:?}"
    );
    assert!(
        !first.contains("MARK_SECOND"),
        "**second の出力が first へ混ざった**: {first:?}"
    );
    assert!(
        !second.contains("MARK_FIRST"),
        "**first の出力が second へ混ざった**: {second:?}"
    );

    // **宛先の出力を指す。**画面はこれを見て描きます。
    assert!(
        engine.stream().await.plain_tail().contains("MARK_SECOND"),
        "宛先は second なのに、second の出力を指していない"
    );
    engine.focus("first").await.expect("向けられない");
    assert!(
        engine.stream().await.plain_tail().contains("MARK_FIRST"),
        "宛先を first へ戻したのに、first の出力を指していない"
    );

    let _ = engine.console_stop(Actor::Human, None).await;
    engine.focus("second").await.expect("向けられない");
    let _ = engine.console_stop(Actor::Human, None).await;
}

#[tokio::test]
async fn reading_one_console_shows_only_that_console() {
    // **#21 の②で約束したこと**（2026-10-02 のコメント）——
    //
    // > **`run_readonly` や `read_log` の出力は `read_console` に出ません。**
    // > 逆に、画面が見ている共有の出力（`read_stream`）はそのままです
    //
    // 接続ごとに分けるだけでは足りません。**同じ接続の中に、端末の出力と
    // 用途別ツールの出力が両方流れます。**端末だけを読む口が無いと、
    // AI は「シェルが言ったこと」と「ツールが言ったこと」を区別できません。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;

    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    engine
        .console_type(Actor::Human, None, b"echo FROM_THE_SHELL\n")
        .await
        .expect("打てない");

    // 用途別ツールを 1 本走らせる。**これは端末ではありません。**
    let _ = engine.disk_usage(Actor::Human).await;

    for _ in 0..50 {
        if engine
            .console_tail(None)
            .await
            .ok()
            .flatten()
            .is_some_and(|tail| tail.contains("FROM_THE_SHELL"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let only_console = engine
        .console_tail(None)
        .await
        .expect("端末の出力を読めない")
        .expect("端末の出力が無い");
    let shared = engine.stream().await.plain_tail();

    assert!(
        only_console.contains("FROM_THE_SHELL"),
        "端末が言ったことが端末の出力に無い: {only_console:?}"
    );
    assert!(
        !only_console.contains("$ df"),
        "**用途別ツールの出力が端末の出力へ混ざった**: {only_console:?}"
    );
    // **画面の側は、そのまま両方見えます。**ここは 1 ミリも変えません。
    assert!(
        shared.contains("FROM_THE_SHELL"),
        "画面の側に端末の出力が来ていない: {shared:?}"
    );
    assert!(
        shared.contains("df"),
        "画面の側に用途別ツールの出力が来ていない: {shared:?}"
    );

    let _ = engine.console_stop(Actor::Human, None).await;
    // **止めたら、その端末の出力も残しません。**番号を使い回さないのと同じ理由 ——
    // 閉じた端末を読めると、AI は「まだ生きている」と読みます。
    assert_eq!(
        engine.console_tail(None).await.expect("読めない"),
        None,
        "止めたのに読めた"
    );
}

#[tokio::test]
async fn two_consoles_on_the_same_server_never_mix_their_output() {
    // **実運用の言葉**（2026-10-02）——
    //
    // > **同じサーバに２画面入る場合もある。**タブとか、画面分割できると尚良い
    //
    // 接続を鍵にしていた間は、これが表せませんでした。番号で持つようにしたので
    // 立てられますが、**出力が混ざったら意味がありません** ——
    // 人は左右の面を見比べて作業するので、両方に同じものが出ると
    // **どちらで打ったのか分かりません。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;
    let on = engine.active().await.expect("繋がっていない").id;

    let first = engine
        .console_open_new(Actor::Human, &on, 80, 24)
        .await
        .expect("1 枚目が開けない");
    let second = engine
        .console_open_new(Actor::Human, &on, 80, 24)
        .await
        .expect("**同じサーバに 2 枚目が開けない**");
    assert_ne!(first, second, "番号が同じ");

    // **別のシェルであること。**同じ PTY を 2 回見せているなら、印が両方に出ます。
    engine
        .console_type_into(Actor::Human, first, b"echo IN_THE_FIRST\n")
        .await
        .expect("1 枚目に打てない");
    engine
        .console_type_into(Actor::Human, second, b"echo IN_THE_SECOND\n")
        .await
        .expect("2 枚目に打てない");

    for _ in 0..50 {
        let a = engine.console_tail_of(first).await.unwrap_or_default();
        let b = engine.console_tail_of(second).await.unwrap_or_default();
        if a.contains("IN_THE_FIRST") && b.contains("IN_THE_SECOND") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let a = engine
        .console_tail_of(first)
        .await
        .expect("1 枚目の出力が無い");
    let b = engine
        .console_tail_of(second)
        .await
        .expect("2 枚目の出力が無い");

    assert!(a.contains("IN_THE_FIRST"), "1 枚目に出ていない: {a:?}");
    assert!(b.contains("IN_THE_SECOND"), "2 枚目に出ていない: {b:?}");
    assert!(
        !a.contains("IN_THE_SECOND"),
        "**2 枚目の出力が 1 枚目へ混ざった**: {a:?}"
    );
    assert!(
        !b.contains("IN_THE_FIRST"),
        "**1 枚目の出力が 2 枚目へ混ざった**: {b:?}"
    );

    // **一覧に 2 本出る。**番号で見分けられる。
    let open = engine.console_list().await;
    assert_eq!(open.len(), 2, "{open:?}");
    assert!(open.iter().all(|held| held.connection == on));

    // **接続の名前で指すと断る。**勝手に 1 本選ばない。
    let guessed = engine
        .console_type(Actor::Human, Some(&on), b"echo X\n")
        .await;
    assert!(
        matches!(guessed, Err(EngineError::ConsoleAmbiguous { open: 2 })),
        "2 本あるのに名前で打てた: {guessed:?}"
    );

    // 片方を止めても、もう片方は残る。
    engine
        .console_stop_of(Actor::Human, first)
        .await
        .expect("止められない");
    assert_eq!(engine.console_list().await.len(), 1);
    assert!(
        engine.console_tail_of(second).await.is_some(),
        "残った方が消えた"
    );
    let _ = engine.console_stop_of(Actor::Human, second).await;
}

// --- become = "ask" を、実行体ごと通しで再現する（実機の報告・2026-10-23）-------
//
// 実機（Windows）で、人が画面にパスワードを入れたのに sudo が
// 「パスワードが与えられませんでした」と返しました。
//
// SSH 層だけの試験（`sshboard-ssh/tests/live.rs`）では **root になれます。**
// ここでは**実行体の全経路**を通します ——
// 登録（`become = "ask"`）→ AI が頼む → 人が許してパスワードを入れる →
// AI がもう一度呼ぶ → 札と秘密が消費される → `sudo -S -p ''` へ食わせる。
//
// **鍵束は使いません。**`key_path` を省くと、`connect` の引数のパスワードで繋がります
// （画面で人が打ったときと同じ道）。

/// `pw` で繋ぐ一覧。**sudo はパスワードを求める**（Dockerfile・`NOPASSWD` 無し）。
async fn registry_ask(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"pw\"\nname = \"password user\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"pw\"\n\
         fingerprint = \"{}\"\ntag = \"test\"\nwrite_roots = []\nbecome = \"ask\"\n",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"whoami-root\"\n\
         run = \"sudo id -u\"\ndescription = \"root になれるか\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    path
}

#[tokio::test]
async fn a_password_the_person_typed_reaches_sudo_through_the_whole_engine() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_ask(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    // AI が頼む。**まだ走りません。**
    let asked = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(asked, Err(EngineError::OperationApprovalNeeded { .. })),
        "頼まずに走っている: {asked:?}"
    );
    let standing = engine.operation_request().expect("問いが立っていない");
    assert!(
        standing.needs_secret,
        "パスワードを聞く形になっていない: {standing:?}"
    );
    assert!(
        standing.runs.starts_with("sudo -S -p ''"),
        "打つものが `-S` になっていない: {}",
        standing.runs
    );

    // 人が許し、その場でパスワードを入れる。
    engine
        .answer_operation(Actor::Human, true, Some("sshboard-test-password".into()))
        .await
        .expect("人が許せない");

    // AI がもう一度呼ぶ。**ここで秘密が sudo へ食わされる。**
    let ran = engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("許可のあとに走らない");
    assert_eq!(
        ran.out.trim(),
        "0",
        "**人が入れたパスワードが sudo に届いていません。**stdout={:?} stderr={:?}",
        ran.out,
        ran.err
    );
}

#[tokio::test]
async fn a_wrong_password_typed_by_the_person_gives_sudos_three_lines() {
    // **実機で出た 3 行は「違う字」でも出る。**それをこちらでも押さえておきます。
    // 診断の「秘密を渡しました」と並べて読めば、**打ち間違いか経路か**が割れます。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_ask(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation(Actor::Human, true, Some("not-the-password".into()))
        .await
        .expect("人が許せない");

    let ran = engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("コマンド自体は返るはず（失敗で）");
    assert_ne!(ran.out.trim(), "0", "違うパスワードで root になれている");
    let said = ran.err.to_lowercase();
    assert!(
        said.contains("incorrect password")
            || said.contains("間違え")
            || said.contains("try again"),
        "sudo の断りが出ていない: {:?}",
        ran.err
    );
}

// --- become を書いていない接続で、パスワードの要る sudo（Windows 実機・2026-10-26）------
//
// `operations.toml` の `sudo pm2 list` を AI が頼み、人は［許可］を押した。
// **パスワードの欄は出ず**、sudo は「パスワードが与えられませんでした」で落ちた。
// 診断には「秘密を渡しました／空でした」が 1 行も無い ——
// **その接続の上げ方が「上げない」（既定）だった。**
//
// 既定は正しい（NOPASSWD ならそのまま通る）。**欠けていたのは、落ちたときに
// 「この接続には become が書かれていない」と人へ言うこと。**

/// `pw` で繋ぐ一覧。**become を書かない**（既定の「上げない」）。
async fn registry_without_become(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"pw\"\nname = \"password user\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"pw\"\n\
         fingerprint = \"{}\"\ntag = \"test\"\nwrite_roots = []\n",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"whoami-root\"\n\
         run = \"sudo id -u\"\ndescription = \"root になれるか\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    path
}

#[tokio::test]
async fn a_sudo_that_wants_a_password_says_become_is_not_set() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_without_become(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    // 実機と同じ並び: AI が頼む → 人が許す（**パスワードの欄は出ない**）→ AI がもう一度。
    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    let standing = engine.operation_request().expect("問いが立っていない");
    assert!(
        !standing.needs_secret,
        "become が無いのにパスワードを聞いている"
    );
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let ran = engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("コマンド自体は返るはず（失敗で）");
    assert_ne!(ran.out.trim(), "0", "パスワード無しで root になれている");

    let said = engine
        .diagnostics()
        .recent(50)
        .into_iter()
        .map(|event| event.message)
        .collect::<Vec<_>>();
    assert!(
        said.iter()
            .any(|line| line.contains("whoami-root") && line.contains("become")),
        "**become が書かれていないことを、人へ言っていない**: {said:?}"
    );
}

// --- 2 本繋いでいると、操作は「画面が見ている方」へ行く（Windows 実機・2026-10-26 続き）------
//
// dk008 には `become = "ask"` が書いてあった（2 日前から）。なのにパスワードの欄は出ず、
// 診断は「尋ねています」「許可しました」の 2 行だけ。**そのとき接続は 2 本開いていた。**
//
// 操作は「いま宛先の接続」で走ります（人がタブを押すと宛先が変わる・D?）。
// 宛先が become の無い方なら、欄が出ないのは**正しい**。
// **欠けていたのは、どの接続で尋ね・どの接続で走ったかが、どこにも出ていないこと**でした。

/// `pw` で 2 本。**片方だけ become = "ask"。**
async fn registry_two_ways(dir: &tempfile::TempDir) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let fingerprint = known_fingerprint().await;
    let toml = format!(
        "version = 1\n\n\
         [[connections]]\nid = \"with-ask\"\nname = \"asks\"\nhost = \"{HOST}\"\nport = {PORT}\n\
         user = \"pw\"\nfingerprint = \"{fingerprint}\"\ntag = \"test\"\nwrite_roots = []\nbecome = \"ask\"\n\n\
         [[connections]]\nid = \"plain\"\nname = \"plain\"\nhost = \"{HOST}\"\nport = {PORT}\n\
         user = \"pw\"\nfingerprint = \"{fingerprint}\"\ntag = \"test\"\nwrite_roots = []\n"
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"whoami-root\"\n\
         run = \"sudo id -u\"\ndescription = \"root になれるか\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    path
}

#[tokio::test]
async fn the_question_names_the_connection_it_will_run_on() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_two_ways(&dir).await);
    let pw = || Some("sshboard-test-password".into());
    engine
        .connect(Actor::Human, "with-ask", pw())
        .await
        .expect("with-ask");
    engine
        .connect(Actor::Human, "plain", pw())
        .await
        .expect("plain");
    // 人が become の無い方のタブを見ている。
    engine.focus("plain").await.expect("宛先を変えられない");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    let standing = engine.operation_request().expect("問いが立っていない");
    // **画面の問いに、どの接続で走るかが載っていること。**
    assert_eq!(standing.connection, "plain", "問いに宛先が載っていない");
    assert!(
        !standing.needs_secret,
        "become の無い方でパスワードを聞いている"
    );

    // **診断にも、どの接続の話かが残ること。**実機ではここが空で、割れなかった。
    let asked = engine
        .diagnostics()
        .recent(50)
        .into_iter()
        .find(|event| event.message.contains("whoami-root を走らせてよいか"))
        .expect("尋ねた行が無い");
    assert_eq!(
        asked.connection.as_deref(),
        Some("plain"),
        "診断に接続が残っていない"
    );
}

#[tokio::test]
async fn an_approval_does_not_follow_the_focus_to_another_connection() {
    // **人が許したのは「その接続で」走らせること。**
    // 許したあとでタブを移したら、移った先で走らせない（問い直す）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_two_ways(&dir).await);
    let pw = || Some("sshboard-test-password".into());
    engine
        .connect(Actor::Human, "with-ask", pw())
        .await
        .expect("with-ask");
    engine
        .connect(Actor::Human, "plain", pw())
        .await
        .expect("plain");
    engine.focus("plain").await.expect("宛先");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    // 許したあとで、人が別のタブへ移った。
    engine.focus("with-ask").await.expect("宛先");

    let moved = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(moved, Err(EngineError::OperationApprovalNeeded { .. })),
        "plain で許した札で、with-ask で走っている: {moved:?}"
    );
    let standing = engine.operation_request().expect("問い直していない");
    assert_eq!(standing.connection, "with-ask");
    assert!(
        standing.needs_secret,
        "with-ask は become = ask なのにパスワードを聞いていない"
    );
}

// --- 送りが詰まっても、他の端末の呼び出しは返る（Windows 実機・2026-10-26）---------
//
// 人が握りを取り返して `su -` を打ち、［AI に渡す］を押した直後から、
// AI の `read_console` も `list_consoles` も 120 秒返らなくなった（同じ日に 3 回）。
//
// 打鍵（`console_type_into`）と窓の大きさ（`console_resize`）が、
// **端末全体の錠を握ったまま SSH の送りを待っていました。**
// 送りが詰まると（流量制御・眠りから覚めた直後の通り道など）、
// 錠を待つ他の呼び出しが**全部**止まります。
//
// ここでは送りを本当に詰まらせます —— 改行の無い大きな貼り付けは、
// 端末の行の入れ物（canonical モード）が一杯になったところで読まれなくなり、
// SSH の窓が閉じて `data` の送りが返らなくなります。

#[tokio::test]
async fn a_stalled_send_does_not_lock_up_every_other_console_call() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = std::sync::Arc::new(engine_connected(&dir).await);
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    let opened = engine
        .console_list()
        .await
        .into_iter()
        .next()
        .expect("端末が無い");

    // 改行の無い 8 MiB。**SSH の窓（既定 2 MiB 前後）を超えて詰まる。**
    let flood = vec![b'x'; 8 * 1024 * 1024];
    let typing = {
        let engine = std::sync::Arc::clone(&engine);
        tokio::spawn(async move { engine.console_type(Actor::Human, None, &flood).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;

    // **詰まっている間も、他の呼び出しは返ること。**
    let listed =
        tokio::time::timeout(std::time::Duration::from_secs(3), engine.console_list()).await;
    assert!(
        listed.is_ok(),
        "**送りが詰まると、list_consoles まで返らない**"
    );
    let tail = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        engine.console_tail_of(opened.id),
    )
    .await;
    assert!(
        tail.is_ok(),
        "**送りが詰まると、read_console まで返らない**"
    );
    let resized = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        engine.console_resize(None, 100, 30),
    )
    .await;
    assert!(
        resized.is_ok(),
        "**送りが詰まると、窓の大きさも伝えられない**"
    );

    // 後始末。止めれば送りも終わる。
    let _ = engine.console_stop(Actor::Human, None).await;
    typing.abort();
}

// --- シェルが終わったら、その端末は閉じた扱いにする（実機・2026-10-26）-------------
//
// > こうなったとき、ターミナル表示をもどしてほしいですね。初期？のときとか。
// > いわゆるクローズされるはずなのでターミナルの場合
//
// `su -` → `exit` → もう一度 `exit` でログインシェルも抜けると、「ログアウト」の
// 文字が出たまま、終わった端末が一覧にも画面にも残っていました。読む側はシェルの
// 終わりで止まっていたが、**実行体へ知らせる道が無かった。**

#[tokio::test]
async fn a_console_whose_shell_exits_is_closed() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = std::sync::Arc::new(engine_connected(&dir).await);
    let reaper = {
        let engine = std::sync::Arc::clone(&engine);
        tokio::spawn(async move { engine.run_console_reaper().await })
    };
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("開けない");
    assert_eq!(engine.console_list().await.len(), 1);

    engine
        .console_type(Actor::Human, None, b"exit\n")
        .await
        .expect("打てない");

    let closed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !engine.console_list().await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "**シェルが終わったのに、端末が残っている**");
    assert_eq!(
        engine.console_holder_active().await,
        None,
        "握りが残っている"
    );
    let said = engine
        .diagnostics()
        .recent(20)
        .into_iter()
        .map(|event| event.message)
        .collect::<Vec<_>>();
    assert!(
        said.iter().any(|line| line.contains("シェルが終わった")),
        "閉じた理由が残っていない: {said:?}"
    );
    reaper.abort();
}

// --- 人の端末が在る接続で、AI が許可をもらってから開くと「2 本」と断られた（実機・2026-10-26）------
//
// kd001 で人が端末 #3 を開いて su していた。AI が console_open を頼み、人が許可。
// 呼び直すと「その接続には端末が 2 本あります。番号で指してください」—— list_consoles には
// #3 の 1 本だけ。**許可の印（シェルの無い握りだけの控え）まで数えていた。**
// console_open には番号の引数が無いので、AI からは抜け出せない。

#[tokio::test]
async fn the_ai_takes_over_the_persons_console_once_allowed() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("人が開けない");
    let persons = engine.console_list().await;
    assert_eq!(persons.len(), 1);

    let asked = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(asked, Err(EngineError::ConsoleApprovalNeeded)),
        "頼まずに握った: {asked:?}"
    );
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");

    let opened = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(opened, Ok(sshboard_engine::ConsoleOpened::TookOver)),
        "**許可したのに AI が開けない**: {opened:?}"
    );
    let now = engine.console_list().await;
    assert_eq!(
        now.len(),
        1,
        "端末が増えた（人のシェルを引き継いでいない）: {now:?}"
    );
    assert_eq!(now[0].id, persons[0].id, "別の端末になった");
    assert_eq!(now[0].holder, Actor::Ai);
}

#[tokio::test]
async fn an_old_allowance_does_not_make_the_persons_new_console_count_twice() {
    // 実機の並び: AI が頼み、人が許可（シェルはまだ無い・許可の控えだけ）→
    // 人が同じ接続に新しく 1 枚開く → AI も人も、接続の名前で指すと「2 本」と断られた。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;
    let on = engine.active().await.expect("宛先が無い").id;

    let _ = engine.console_open(Actor::Ai, None, 80, 24).await;
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");
    // AI はまだ開いていない。人が先に、同じ接続へ新しく開く。
    engine
        .console_open_new(Actor::Human, &on, 80, 24)
        .await
        .expect("人が新しく開けない");
    assert_eq!(
        engine.console_list().await.len(),
        1,
        "見えている端末は 1 本のはず"
    );

    // 人が渡せること（画面の［AI に渡す］）。
    engine
        .console_give(None)
        .await
        .expect("**見えているのは 1 本なのに、人が渡せない**");
    let now = engine.console_list().await;
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].holder, Actor::Ai);

    // AI が接続の名前で開けること（握り直し）。
    let opened = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(opened, Ok(sshboard_engine::ConsoleOpened::TookOver)),
        "**見えているのは 1 本なのに、AI が開けない**: {opened:?}"
    );
}

// --- 「今後も許可」を本物の接続で（D47 改・2026-10-26）--------------------------------

#[tokio::test]
async fn allowing_from_now_on_stays_with_that_connection_and_still_has_a_ceiling() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_two_ways(&dir).await);
    let pw = || Some("sshboard-test-password".into());
    engine
        .connect(Actor::Human, "with-ask", pw())
        .await
        .expect("with-ask");
    engine
        .connect(Actor::Human, "plain", pw())
        .await
        .expect("plain");
    engine.focus("plain").await.expect("宛先");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation_standing(Actor::Human, None)
        .await
        .expect("今後も許可できない");

    // **別の接続には付いてこない。**with-ask はパスワードの要る問いになる。
    engine.focus("with-ask").await.expect("宛先");
    let elsewhere = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(
            elsewhere,
            Err(EngineError::OperationApprovalNeeded {
                needs_secret: true,
                ..
            })
        ),
        "**plain の今後も許可が with-ask に付いてきた**: {elsewhere:?}"
    );
    // **パスワードを入れずに、パスワードの要る問いへ今後も許可は付けられない。**
    assert!(
        engine
            .answer_operation_standing(Actor::Human, None)
            .await
            .is_err(),
        "**パスワード無しで、パスワードの要る操作を今後も許可できてしまう**"
    );
    assert_eq!(
        engine.standing_allowances().await.len(),
        1,
        "with-ask の分が増えた"
    );

    // 上限は**操作ごと**（接続をまたいで数える・D45）。plain へ戻って使い切る。
    engine.focus("plain").await.expect("宛先");
    // 上限（5 回/時）まで、尋ねずに走る。
    for n in 0..5 {
        let ran = engine.run_operation(Actor::Ai, "whoami-root").await;
        assert!(
            !matches!(ran, Err(EngineError::OperationApprovalNeeded { .. })),
            "{n} 回目で尋ねている: {ran:?}"
        );
    }
    // **上限はそのまま効く。**
    let over = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(over, Err(EngineError::OperationCeiling { .. })),
        "**今後も許可で、上限が効いていない**: {over:?}"
    );
}

#[tokio::test]
async fn with_two_real_shells_the_ai_opens_the_one_it_was_given() {
    // 実機（2026-11-02・0.1.34）: 人が同じ接続に本物のシェルを 2 本（#1・#2）立てた。
    // AI が頼み、人が許可（#1 の握りが AI へ）。呼び直すと「2 本あります。番号で指して」。
    // list_consoles では #1 を AI が握っているのに。console_open に番号の引数は無い。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_connected(&dir).await;
    let on = engine.active().await.expect("宛先が無い").id;
    engine
        .console_open(Actor::Human, None, 80, 24)
        .await
        .expect("人の 1 本目");
    engine
        .console_open_new(Actor::Human, &on, 80, 24)
        .await
        .expect("人の 2 本目");
    assert_eq!(engine.console_list().await.len(), 2);

    let _ = engine.console_open(Actor::Ai, None, 80, 24).await;
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");
    let held = engine
        .console_list()
        .await
        .into_iter()
        .find(|c| c.holder == Actor::Ai)
        .expect("許可したのに、AI の握っている端末が無い");

    let opened = engine.console_open(Actor::Ai, None, 80, 24).await;
    assert!(
        matches!(opened, Ok(sshboard_engine::ConsoleOpened::TookOver)),
        "**握っている端末があるのに、AI が開けない**: {opened:?}"
    );
    let now = engine.console_list().await;
    assert_eq!(now.len(), 2, "端末が増えた・減った: {now:?}");
    assert_eq!(
        now.iter().find(|c| c.holder == Actor::Ai).map(|c| c.id),
        Some(held.id),
        "渡された端末とは別のものを握った"
    );
}

#[tokio::test]
async fn a_check_runs_each_step_judges_it_and_remembers_the_last_value() {
    // **点検表（D72）。**手順は許可リストの id を指すだけで、走るのは人が書いた文字列。
    // 悪しが出ても最後まで回し、2 回目には前回の値を添える。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(
        dir.path().join("readonly.toml"),
        "version = 1\n\
         [[command]]\nid = \"disk\"\nrun = \"echo ' 42%'\"\n\
         [[command]]\nid = \"svc\"\nrun = \"echo inactive; exit 3\"\n\
         [[command]]\nid = \"quiet\"\nrun = \"echo all quiet\"\n",
    )
    .expect("許可リストを書けない");
    std::fs::write(
        dir.path().join("checks.toml"),
        "version = 1\n[[check]]\nid = \"morning\"\n\
         [[check.step]]\nreadonly = \"disk\"\nbelow = 90\n\
         [[check.step]]\nreadonly = \"svc\"\ncontains = \"active\"\n\
         [[check.step]]\nreadonly = \"quiet\"\nabsent = \"Out of memory\"\n",
    )
    .expect("点検表を書けない");
    let engine = engine_connected(&dir).await;

    let first = engine
        .run_check(Actor::Human, "morning")
        .await
        .expect("回せない");

    assert_eq!(
        (first.good, first.bad, first.unknown),
        (2, 1, 0),
        "実際: {first:#?}"
    );
    assert_eq!(first.steps[0].judged.value, "42%");
    assert!(
        first.steps.iter().all(|step| step.previous.is_none()),
        "初回に前回がある"
    );
    assert_eq!(first.connection.as_deref(), Some("local"));

    let second = engine
        .run_check(Actor::Human, "morning")
        .await
        .expect("回せない");
    let earlier = second.steps[0].previous.as_ref().expect("前回の値が無い");
    assert_eq!(earlier.value, "42%");
}

#[tokio::test]
async fn a_run_that_could_not_measure_keeps_the_last_measured_value() {
    // **測れなかった回で、前回の値を空にしない**（コードレビュー M1・2026-11-06）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(
        dir.path().join("readonly.toml"),
        "version = 1\n[[command]]\nid = \"disk\"\nrun = \"echo ' 42%'\"\n",
    )
    .expect("許可リストを書けない");
    std::fs::write(
        dir.path().join("checks.toml"),
        "version = 1\n[[check]]\nid = \"morning\"\n[[check.step]]\nreadonly = \"disk\"\nbelow = 90\n",
    )
    .expect("点検表を書けない");
    let engine = engine_connected(&dir).await;
    engine
        .run_check(Actor::Human, "morning")
        .await
        .expect("回せない");

    // **同じ接続のまま、測れない回**（許可リストから一時的に外れた）。
    let allowed = std::fs::read_to_string(dir.path().join("readonly.toml")).expect("読めない");
    std::fs::write(dir.path().join("readonly.toml"), "version = 1\n").expect("書けない");
    let blind = engine
        .run_check(Actor::Human, "morning")
        .await
        .expect("回せない");
    assert_eq!(blind.unknown, 1);

    // 戻して回す。**前回は、測れた 42% のまま。**
    std::fs::write(dir.path().join("readonly.toml"), allowed).expect("書けない");
    let again = engine
        .run_check(Actor::Human, "morning")
        .await
        .expect("回せない");
    let earlier = again.steps[0].previous.as_ref().expect("前回の値が消えた");
    assert_eq!(earlier.value, "42%");
}

// --- sudo のパスワードを毎回入れさせない（オーナーの指摘・2026-11-16）-----------
//
// 「1 回だけ許可」と毎回のパスワードでは、人が AI に任せる意味がありません。
// **1 回入れて「今後も許可」を押せば、あとは人なしで回る**ことを測ります。

#[tokio::test]
async fn a_sudo_operation_allowed_for_good_runs_again_without_asking() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_ask(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation_standing(Actor::Human, Some("sshboard-test-password".into()))
        .await
        .expect("パスワードの要る操作を今後も許可できない");

    for round in 0..3 {
        let ran = engine
            .run_operation(Actor::Ai, "whoami-root")
            .await
            .unwrap_or_else(|error| panic!("{round} 回目で止まった（人を待たせた）: {error:?}"));
        assert_eq!(ran.out.trim(), "0", "{round} 回目: stderr={:?}", ran.err);
        assert!(
            engine.operation_request().is_none(),
            "{round} 回目で人に聞いている"
        );
    }
}

#[tokio::test]
async fn a_password_typed_once_is_not_asked_for_again_on_the_next_approval() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_ask(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation(Actor::Human, true, Some("sshboard-test-password".into()))
        .await
        .expect("人が許せない");
    engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("1 回目が走らない");

    // 2 回目の問いには、**パスワードの欄を出さない**（覚えている）。
    let again = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(
            again,
            Err(EngineError::OperationApprovalNeeded {
                needs_secret: false,
                ..
            })
        ),
        "**2 回目もパスワードを聞いている**: {again:?}"
    );
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let ran = engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("2 回目が走らない");
    assert_eq!(ran.out.trim(), "0", "stderr={:?}", ran.err);
}

#[tokio::test]
async fn a_remembered_password_that_sudo_refuses_is_dropped_and_asked_again() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_ask(&dir).await);
    engine
        .connect(Actor::Human, "pw", Some("sshboard-test-password".into()))
        .await
        .expect("パスワードで繋がらない");

    let _ = engine.run_operation(Actor::Ai, "whoami-root").await;
    engine
        .answer_operation_standing(Actor::Human, Some("not-the-password".into()))
        .await
        .expect("今後も許可できない");
    let ran = engine
        .run_operation(Actor::Ai, "whoami-root")
        .await
        .expect("コマンド自体は返るはず（失敗で）");
    assert!(!ran.succeeded(), "違うパスワードで通った");

    // **違うものを食わせ続けない。**次は欄を出して聞き直す。
    let next = engine.run_operation(Actor::Ai, "whoami-root").await;
    assert!(
        matches!(
            next,
            Err(EngineError::OperationApprovalNeeded {
                needs_secret: true,
                ..
            })
        ),
        "**断られたパスワードを使い続けている**: {next:?}"
    );
}

// --- `{file}`：AI が置いたバッチを、AI が試しに回す（2026-11-16）-----------------
//
// 「AI が置いたバッチを試しに回して、cron に載せる」を、バッチごとに人が
// 操作を書き足さずに済ませる。**渡せるのは書き込み先の下のパスだけ。**

async fn registry_with_batch_runner(dir: &tempfile::TempDir) -> PathBuf {
    let path = registry(dir, &["/home/probe/upload"]).await;
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"try-batch\"\n\
         run = \"sh {file} --dry-run\"\ndescription = \"置いたバッチを試しに回す\"\nmax_per_hour = 20\n",
    )
    .expect("操作の一覧を書けない");
    path
}

#[tokio::test]
async fn the_ai_can_try_a_batch_it_placed_without_the_person_writing_a_new_operation() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_with_batch_runner(&dir).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let batch = format!("/home/probe/upload/{}.sh", fresh_name("batch"));
    engine
        .upload_bytes(Actor::Ai, &batch, b"echo \"ran with $1\"\n")
        .await
        .expect("バッチを置けない");

    // 1 回目は人に聞く。**見せるのは、パスを埋めたあとの文字列。**
    let asked = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&batch))
        .await;
    assert!(
        matches!(asked, Err(EngineError::OperationApprovalNeeded { .. })),
        "聞かずに走った: {asked:?}"
    );
    let shown = engine.operation_request().expect("問いが立っていない");
    assert_eq!(shown.runs, format!("sh '{batch}' --dry-run"));

    // 外すまで許可 → 以後は人なしで回る。
    engine
        .answer_operation_standing(Actor::Human, None)
        .await
        .expect("今後も許可できない");
    let ran = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&batch))
        .await
        .expect("許したのに走らない");
    assert_eq!(ran.out.trim(), "ran with --dry-run", "stderr={:?}", ran.err);

    // **別のバッチも、そのまま回る**（バッチごとに人が書き足さない）。
    let another = format!("/home/probe/upload/{}.sh", fresh_name("batch"));
    engine
        .upload_bytes(Actor::Ai, &another, b"echo second\n")
        .await
        .expect("2 本目を置けない");
    let ran = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&another))
        .await
        .expect("2 本目で人を待たせた");
    assert_eq!(ran.out.trim(), "second");
}

#[tokio::test]
async fn a_file_argument_that_is_a_symlink_out_of_the_write_roots_is_refused() {
    // 綴りは書き込み先の下でも、リンクなら走るのは囲いの外の物。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_with_batch_runner(&dir).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    let link = format!("/home/probe/upload/{}.sh", fresh_name("link"));
    let made = engine
        .exec(Actor::Human, &format!("ln -s /etc/profile {link}"))
        .await
        .expect("リンクを作れない");
    assert_eq!(made.status, Some(0), "リンクを作れない: {}", made.err);

    let refused = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&link))
        .await;

    assert!(
        matches!(refused, Err(EngineError::BadArgument(_))),
        "囲いの外を指すリンクを渡せてしまう: {refused:?}"
    );
    assert!(
        engine.operation_request().is_none(),
        "断るべきものを人に聞いている"
    );
}

#[tokio::test]
async fn a_named_connection_that_is_closed_does_not_fall_back_to_the_one_on_screen() {
    // **人のファイル操作は、一覧を読んだ接続を名指しする。**
    // その接続が閉じていたら、画面の宛先（AI も動かせる）へ流さずに断る ——
    // 流すと、1 台目で押した［削除］が 2 台目の同じパスに届く。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    for id in ["first", "second"] {
        engine
            .connect(Actor::Human, id, None)
            .await
            .expect("繋がらない");
    }
    let victim = format!("/home/probe/upload/{}.txt", fresh_name("named"));
    engine.focus("second").await.expect("向けられない");
    engine
        .upload_bytes(Actor::Human, &victim, b"keep me")
        .await
        .expect("置けない");

    // 名指しは、宛先が動いても動かない。
    engine.focus("second").await.expect("向けられない");
    let listed = engine
        .on("first", engine.list_dir(Actor::Human, "/home/probe/upload"))
        .await;
    assert!(listed.is_ok(), "名指しした接続で読めない: {listed:?}");

    // 名指しした接続が閉じた。**宛先（second）は開いたまま。**
    engine.disconnect(Actor::Human, Some("first")).await;
    let removed = engine
        .on("first", engine.remove_file(Actor::Human, &victim))
        .await;

    assert!(
        matches!(removed, Err(EngineError::NotConnected)),
        "閉じた接続への操作が、どこかへ届いた: {removed:?}"
    );
    assert_eq!(
        engine
            .read_file(Actor::Human, &victim)
            .await
            .expect("画面の宛先のファイルが消えている"),
        b"keep me"
    );
}

#[tokio::test]
async fn a_file_outside_the_write_roots_is_refused_before_anything_runs() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_with_batch_runner(&dir).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    for outside in [
        "/etc/passwd",
        "/home/probe/upload/../.bashrc",
        "relative.sh",
    ] {
        let refused = engine
            .run_operation_with(Actor::Ai, "try-batch", Some(outside))
            .await;
        assert!(
            matches!(refused, Err(EngineError::BadArgument(_))),
            "{outside} を渡せてしまう: {refused:?}"
        );
    }
    assert!(
        engine.operation_request().is_none(),
        "断るべきものを人に聞いている"
    );
    // file の要る操作に、file 無しでは呼べない。
    assert!(matches!(
        engine.run_operation(Actor::Ai, "try-batch").await,
        Err(EngineError::BadArgument(_))
    ));
}

#[tokio::test]
async fn a_one_time_approval_runs_only_the_file_the_person_saw() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_with_batch_runner(&dir).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    let seen = format!("/home/probe/upload/{}.sh", fresh_name("seen"));
    let swapped = format!("/home/probe/upload/{}.sh", fresh_name("swapped"));
    for path in [&seen, &swapped] {
        engine
            .upload_bytes(Actor::Ai, path, b"echo hi\n")
            .await
            .expect("置けない");
    }

    let _ = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&seen))
        .await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");

    // **見せたものと違うパスでは、その札は使えない。**
    let other = engine
        .run_operation_with(Actor::Ai, "try-batch", Some(&swapped))
        .await;
    assert!(
        matches!(other, Err(EngineError::OperationApprovalNeeded { .. })),
        "人が見ていないパスで走った: {other:?}"
    );
}

// --- 使い捨ての VM：初めてのホスト鍵を、毎回人に聞かない（2026-11-16）-------------

fn unpinned_entry(id: &str, key: &Path) -> String {
    format!(
        "[[connections]]\nid = \"{id}\"\nname = \"{id}\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
         key_path = \"{}\"\n\n",
        key.display()
    )
}

#[tokio::test]
async fn a_vm_added_under_a_new_connections_grant_connects_without_a_host_key_question() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let key = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/test-server/.key"
    ));
    if !key.exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let path = dir.path().join("connections.toml");
    // 許可を出す前から在る接続（人がふだん使う側）。
    std::fs::write(
        &path,
        format!("version = 1\n\n{}", unpinned_entry("prod", &key)),
    )
    .expect("一覧を書けない");
    let engine = engine_at(path.clone());

    engine
        .console_grant(
            Actor::Human,
            sshboard_engine::GrantScope::NewConnections,
            std::time::Duration::from_secs(3600),
        )
        .await
        .expect("許可を出せない");

    // 許可のあとに、測定の VM が増える。
    std::fs::write(
        &path,
        format!(
            "version = 1\n\n{}{}",
            unpinned_entry("prod", &key),
            unpinned_entry("vm-1", &key)
        ),
    )
    .expect("一覧を書けない");

    engine
        .connect(Actor::Ai, "vm-1", None)
        .await
        .expect("**新しい VM で、また鍵を聞いている**");
    assert!(engine.host_key_request().is_none(), "問いが残っている");
    let saved = std::fs::read_to_string(&path).expect("読めない");
    assert!(
        saved.contains("fingerprint"),
        "受けた鍵を登録していない（次に食い違いを見分けられない）"
    );

    // **許可の前から在った接続は、元どおり人に聞く。**
    let prod = engine.connect(Actor::Ai, "prod", None).await;
    assert!(
        matches!(prod, Err(EngineError::UntrustedHost { .. })),
        "前から在る接続の鍵まで黙って受けた: {prod:?}"
    );
}

#[tokio::test]
async fn without_a_grant_a_new_vm_still_asks_about_its_host_key() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let key = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/test-server/.key"
    ));
    if !key.exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        format!("version = 1\n\n{}", unpinned_entry("vm-1", &key)),
    )
    .expect("一覧を書けない");
    let engine = engine_at(path);
    let refused = engine.connect(Actor::Ai, "vm-1", None).await;
    assert!(
        matches!(refused, Err(EngineError::UntrustedHost { .. })),
        "許可なしで初見の鍵を受けた: {refused:?}"
    );
}

// --- AI は接続ごとに 1 本（2026-11-17・測定の席から）-----------------------------
//
// AWS と GCP を並べて測るには、AI が 2 台で同時に端末を握れる必要がありました。
// **1 つの接続で AI が握れるのは 1 本のまま**です（どこで打っているかは接続で決まる）。

#[tokio::test]
async fn the_agent_can_hold_consoles_on_two_connections_at_once() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry_pair(&dir).await);
    for id in ["first", "second"] {
        engine
            .connect(Actor::Human, id, None)
            .await
            .expect("繋がらない");
    }
    engine.focus("first").await.expect("向けられない");
    ai_console_open(&engine).await;
    engine.focus("second").await.expect("向けられない");
    ai_console_open(&engine).await;

    let held: Vec<_> = engine
        .console_list()
        .await
        .into_iter()
        .filter(|one| one.holder == Actor::Ai)
        .map(|one| one.connection)
        .collect();
    assert_eq!(held.len(), 2, "AI が 2 台で握れていない: {held:?}");

    // **同じ接続で 2 本目は握らない。**
    let more = engine.console_open_new(Actor::Ai, "second", 80, 24).await;
    assert!(more.is_err(), "同じ接続で AI が 2 本握れた: {more:?}");

    let _ = engine.console_stop(Actor::Human, None).await;
}

// --- 書き込み先の中での改名・削除（Issue #27・2026-11-19） --------------------
//
// `write_file` で中身を潰せるのに、ファイルを消す・名前を変えることはできなかった。
// `.bak` へ退避するだけで端末を開き、人の許可を待つことになっていた。
// **囲いは動かさない。**移動元と移動先の両方を書き込み先で検査し、ファイル 1 つだけ。

async fn connected_with_upload_root() -> (tempfile::TempDir, Engine, String) {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &["/home/probe/upload"]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    let base = format!("/home/probe/upload/{}", fresh_name("tidy"));
    engine
        .ensure_dir(Actor::Ai, &base)
        .await
        .expect("囲いの中なのに作れない");
    (dir, engine, base)
}

#[tokio::test]
async fn the_agent_can_move_a_file_aside_inside_the_write_roots() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, base) = connected_with_upload_root().await;
    let from = format!("{base}/tenant.json");
    let to = format!("{base}/tenant.json.bak");
    engine
        .upload_bytes(Actor::Ai, &from, b"{\"keep\":true}")
        .await
        .expect("上げられない");

    engine
        .rename_file(Actor::Ai, &from, &to)
        .await
        .expect("囲いの中なのに名前を変えられない");

    let back = engine
        .read_file(Actor::Human, &to)
        .await
        .expect("新しい名前で読めない");
    assert_eq!(back, b"{\"keep\":true}", "中身が変わった");
    assert!(
        engine.read_file(Actor::Human, &from).await.is_err(),
        "元の名前のファイルが残っている"
    );
}

#[tokio::test]
async fn a_rename_that_leaves_or_enters_from_outside_the_write_roots_is_refused() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, base) = connected_with_upload_root().await;
    let inside = format!("{base}/stay.txt");
    engine
        .upload_bytes(Actor::Ai, &inside, b"stay")
        .await
        .expect("上げられない");

    // **囲いの外へ運び出せない。**
    let out = engine
        .rename_file(Actor::Ai, &inside, "/home/probe/carried-out.txt")
        .await;
    assert!(
        matches!(out, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "囲いの外へ運び出せている: {out:?}"
    );
    // **囲いの外から持ち込めない**（外のファイルを動かすのも書き込み）。
    let into = engine
        .rename_file(Actor::Ai, "/home/probe/.bashrc", &format!("{base}/bashrc"))
        .await;
    assert!(
        matches!(into, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "囲いの外のファイルを動かせている: {into:?}"
    );
    assert_eq!(
        engine
            .read_file(Actor::Human, &inside)
            .await
            .expect("消えた"),
        b"stay"
    );
}

#[tokio::test]
async fn a_rename_never_overwrites_a_file_that_is_already_there() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, base) = connected_with_upload_root().await;
    let from = format!("{base}/new.conf");
    let to = format!("{base}/live.conf");
    engine
        .upload_bytes(Actor::Ai, &from, b"new")
        .await
        .expect("上げられない");
    engine
        .upload_bytes(Actor::Ai, &to, b"live")
        .await
        .expect("上げられない");

    let refused = engine.rename_file(Actor::Ai, &from, &to).await;
    assert!(refused.is_err(), "既にあるファイルを潰して名前を変えた");
    assert_eq!(
        engine.read_file(Actor::Human, &to).await.expect("読めない"),
        b"live"
    );
    assert_eq!(
        engine
            .read_file(Actor::Human, &from)
            .await
            .expect("読めない"),
        b"new"
    );
}

#[tokio::test]
async fn the_agent_can_remove_one_file_but_not_a_directory_or_anything_outside() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, base) = connected_with_upload_root().await;
    let gone = format!("{base}/old.json");
    engine
        .upload_bytes(Actor::Ai, &gone, b"old")
        .await
        .expect("上げられない");

    engine
        .remove_file(Actor::Ai, &gone)
        .await
        .expect("囲いの中のファイルを消せない");
    assert!(
        engine.read_file(Actor::Human, &gone).await.is_err(),
        "消したはずのファイルが残っている"
    );

    // **ディレクトリは消さない。**間違えたときの幅が違う。
    let sub = format!("{base}/keep-dir");
    engine.ensure_dir(Actor::Ai, &sub).await.expect("作れない");
    let dir_refused = engine.remove_file(Actor::Ai, &sub).await;
    assert!(dir_refused.is_err(), "ディレクトリを消せている");
    engine
        .list_dir(Actor::Human, &sub)
        .await
        .expect("ディレクトリが消えている");

    let outside = engine.remove_file(Actor::Ai, "/home/probe/.bashrc").await;
    assert!(
        matches!(outside, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "囲いの外を消せている: {outside:?}"
    );
}

// --- 人の画面からの改名・削除（Phase 2・2026-12-08） ---------------------------
//
// 人の画面には上げる・落とす・作るはあっても、消す・名前を変えるが無く、
// 普通の SFTP クライアントでできることに端末が要った。**人は囲いで縛らない**ので、
// AI の書き込み先の外でも通ること、それでも宛先は潰さないことを確かめる。

#[tokio::test]
async fn the_person_can_rename_and_remove_a_file_outside_the_agents_write_roots() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, _base) = connected_with_upload_root().await;
    let outside = format!("/home/probe/{}", fresh_name("person"));
    engine
        .ensure_dir(Actor::Human, &outside)
        .await
        .expect("人が作れない");
    let from = format!("{outside}/a.txt");
    let to = format!("{outside}/b.txt");
    engine
        .upload_bytes(Actor::Human, &from, b"mine")
        .await
        .expect("人が上げられない");

    engine
        .rename_file(Actor::Human, &from, &to)
        .await
        .expect("囲いの外でも人は名前を変えられるはず");
    assert_eq!(
        engine.read_file(Actor::Human, &to).await.expect("読めない"),
        b"mine"
    );

    // **人でも宛先は潰さない。**
    engine
        .upload_bytes(Actor::Human, &from, b"again")
        .await
        .expect("上げられない");
    assert!(
        engine.rename_file(Actor::Human, &from, &to).await.is_err(),
        "人の改名が宛先を潰した"
    );

    engine
        .remove_file(Actor::Human, &to)
        .await
        .expect("囲いの外でも人は消せるはず");
    assert!(
        engine.read_file(Actor::Human, &to).await.is_err(),
        "消したはずのファイルが残っている"
    );
}

// --- 人の画面からの権限の変更（Phase 2・2026-12-08） ---------------------------
//
// SFTP クライアントなら普通にある「権限を変える」が人の画面に無かった。
// **AI には渡さない**（パーミッション変更は AI の側では Phase 2 のまま）。
// 囲いの中でも断る —— 囲いは「どこへ書くか」の線で、権限を変えてよいかの線ではない。

#[tokio::test]
async fn the_person_can_change_a_files_mode_but_the_agent_cannot() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (_dir, engine, base) = connected_with_upload_root().await;
    let path = format!("{base}/script.sh");
    engine
        .upload_bytes(Actor::Ai, &path, b"#!/bin/sh\n")
        .await
        .expect("上げられない");

    engine
        .set_permissions(Actor::Human, &path, 0o750)
        .await
        .expect("人が権限を変えられない");
    let facts = engine.stat(Actor::Human, &path).await.expect("読めない");
    assert_eq!(facts.permissions.as_deref(), Some("0750"));

    // **囲いの中でも、AI は権限を変えられない。**
    let refused = engine.set_permissions(Actor::Ai, &path, 0o777).await;
    assert!(
        matches!(refused, Err(EngineError::Ssh(SshError::WriteRefused(_)))),
        "AI が権限を変えられている: {refused:?}"
    );
    let after = engine.stat(Actor::Human, &path).await.expect("読めない");
    assert_eq!(
        after.permissions.as_deref(),
        Some("0750"),
        "AI の頼みで権限が変わった"
    );

    // **8 進数 4 桁を超える値は送らない**（種別のビットを書き換えない）。
    let too_big = engine.set_permissions(Actor::Human, &path, 0o10_000).await;
    assert!(too_big.is_err(), "権限の範囲外を通した");
}

/// **許した場所の中のリンクが、どこへ着くか**（設定の画面で一覧に出す）。
///
/// 外の席から、許可ディレクトリの中のリンクで AI の書き込みが断られた報告があった。
/// 断られてから気づくのでは遅いので、人が先に見られるようにする。
#[tokio::test]
async fn the_links_inside_the_write_roots_are_listed_with_where_they_land() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let root = format!("/home/probe/upload/{}", fresh_name("fence-links"));
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[&root]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    let made = engine
        .exec(
            Actor::Human,
            &format!("mkdir -p {root}/sub && ln -s /etc {root}/out && ln -s sub {root}/in"),
        )
        .await
        .expect("下ごしらえ");
    assert_eq!(made.status, Some(0), "{}", made.err);

    let found = engine
        .links_in_write_roots(Actor::Human)
        .await
        .expect("調べられない");

    assert!(!found.cut_short, "2 本で切れている");
    let paths: Vec<&str> = found.links.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![format!("{root}/in"), format!("{root}/out")],
        "並びは名前順"
    );
    assert!(matches!(found.links[0].lands, Landing::Inside { .. }));
    assert!(matches!(found.links[1].lands, Landing::Outside { .. }));

    // **件数で切ったら、切ったと言う。**黙って 1 本だけ見せると「それで全部」に見える。
    let cut = engine
        .links_in_write_roots_up_to(Actor::Human, 1)
        .await
        .expect("調べられない");
    assert_eq!(cut.links.len(), 1);
    assert!(cut.cut_short, "切ったことを言っていない");
}

#[tokio::test]
async fn with_no_write_roots_nothing_is_searched() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(registry(&dir, &[]).await);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");

    let found = engine
        .links_in_write_roots(Actor::Human)
        .await
        .expect("空でも失敗にしない");
    assert!(found.links.is_empty() && !found.cut_short);
}
