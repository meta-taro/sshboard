//! 人の画面の転送を、実行体を通して。
//!
//! 見張るのは、**取り消し・失敗のあとに、手元にも途中までのファイルを残さない**ことと、
//! 転送の控えが今までどおり残ることです。
//!
//! サーバーが要る試験は、建っていなければ飛ばします（`sh tools/test-server/up.sh`）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_diag::Diagnostics;
use sshboard_engine::{
    CancelFlag, Direction, Engine, EngineError, Moved, OnConflict, Outcome, TransferWatch,
};
use sshboard_ssh::{Auth, SshError, SshSession, Target, WriteScope};
use sshboard_stream::OutputStream;

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";
const DIR: &str = "/home/probe/upload";

/// 1 回では送り切れない大きさ（取り消しを途中で効かせるため）。
const BIG: usize = 1024 * 1024;

async fn server_is_up() -> bool {
    let up = tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok();
    if !up {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
    }
    up
}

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

fn engine_at(path: PathBuf) -> Engine {
    Engine::new(Band::new(), Arc::new(OutputStream::new()), path)
}

/// 繋いだ実行体。**AI の書き込み先は空のまま**（人の転送は囲いと無関係に通る）。
async fn connected(dir: &tempfile::TempDir) -> Engine {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
         fingerprint = \"{}\"\ntag = \"test\"\n",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    let engine = engine_at(path);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    engine
        .ensure_dir(Actor::Human, DIR)
        .await
        .expect("ディレクトリを作れない");
    engine
}

fn fresh(prefix: &str) -> String {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!(
        "{DIR}/{prefix}-{nanos}-{}",
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )
}

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|n| (n % 251) as u8).collect()
}

fn quiet() -> TransferWatch {
    TransferWatch::new(CancelFlag::new(), |_, _| {})
}

fn cancelling_after_first_chunk() -> TransferWatch {
    let cancel = CancelFlag::new();
    let flag = cancel.clone();
    TransferWatch::new(cancel, move |done, _| {
        if done > 0 {
            flag.cancel();
        }
    })
}

/// そのディレクトリに在る名前。**仮のファイルが残っていないか**を見るため。
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("読めない")
        .map(|entry| {
            entry
                .expect("読めない")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

// --- サーバーが要らない部分 -------------------------------------------------

#[tokio::test]
async fn an_existing_local_file_is_refused_before_the_server_is_touched() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));
    let local = dir.path().join("already-here.txt");
    std::fs::write(&local, b"kept").expect("手元に書けない");

    let result = engine
        .download_file_watched("/etc/hostname", &local, OnConflict::Refuse, &quiet())
        .await;

    assert!(matches!(result, Err(EngineError::Local(_))), "{result:?}");
    assert_eq!(std::fs::read(&local).expect("読めない"), b"kept");
    assert_eq!(names_in(dir.path()), vec!["already-here.txt"]);
}

#[tokio::test]
async fn a_download_that_cannot_start_leaves_no_partial_file() {
    // 繋がっていないので、サーバーへは行けない。**手元に仮のファイルを残さないこと。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));
    let local = dir.path().join("wanted.txt");

    let result = engine
        .download_file_watched("/etc/hostname", &local, OnConflict::Refuse, &quiet())
        .await;

    assert!(
        matches!(result, Err(EngineError::NotConnected)),
        "{result:?}"
    );
    assert!(
        names_in(dir.path()).is_empty(),
        "{:?}",
        names_in(dir.path())
    );
}

#[tokio::test]
async fn a_local_file_that_cannot_be_read_is_a_local_problem() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_at(dir.path().join("connections.toml"));

    let result = engine
        .upload_file_watched(&dir.path().join("not-here.txt"), "/tmp/x", &quiet())
        .await;

    assert!(matches!(result, Err(EngineError::Local(_))), "{result:?}");
}

// --- 実機 -------------------------------------------------------------------

#[tokio::test]
async fn an_upload_lands_and_is_recorded_as_the_persons_transfer() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let local = dir.path().join("up.bin");
    let bytes = payload(BIG);
    std::fs::write(&local, &bytes).expect("手元に書けない");
    let remote = fresh("engine-up");

    let moved = engine
        .upload_file_watched(&local, &remote, &quiet())
        .await
        .expect("上げられない");

    assert_eq!(moved, Moved::All(BIG as u64));
    let back = engine
        .read_file(Actor::Human, &remote)
        .await
        .expect("読み戻せない");
    assert!(back == bytes, "上げたものと読み戻したものが違う");
    let noted = engine.transfers().await;
    let last = noted.last().expect("控えが無い");
    assert_eq!(last.actor, Actor::Human);
    assert_eq!(last.direction, Direction::Up);
    assert_eq!(last.what, remote);
    assert_eq!(last.bytes, BIG as u64);
    assert_eq!(last.outcome, Outcome::Done);
}

#[tokio::test]
async fn a_cancelled_upload_is_recorded_as_stopped_and_leaves_nothing() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let local = dir.path().join("up.bin");
    std::fs::write(&local, payload(BIG)).expect("手元に書けない");
    let remote = fresh("engine-up-cancelled");

    let moved = engine
        .upload_file_watched(&local, &remote, &cancelling_after_first_chunk())
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    assert!(engine.read_file(Actor::Human, &remote).await.is_err());
    let noted = engine.transfers().await;
    let last = noted.last().expect("控えが無い");
    assert!(
        matches!(last.outcome, Outcome::Refused { .. }),
        "取り消したのに、動いたと控えている: {last:?}"
    );
    assert_eq!(last.bytes, 0);
}

#[tokio::test]
async fn a_download_arrives_under_its_own_name_only_when_it_is_whole() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let remote = fresh("engine-down");
    let bytes = payload(BIG);
    engine
        .upload_bytes(Actor::Human, &remote, &bytes)
        .await
        .expect("元のファイルを置けない");
    let landing = tempfile::tempdir().expect("一時ディレクトリ");
    let local = landing.path().join("down.bin");

    let moved = engine
        .download_file_watched(&remote, &local, OnConflict::Refuse, &quiet())
        .await
        .expect("落とせない");

    assert_eq!(moved, Moved::All(BIG as u64));
    assert!(std::fs::read(&local).expect("読めない") == bytes);
    assert_eq!(names_in(landing.path()), vec!["down.bin"]);
    let noted = engine.transfers().await;
    let last = noted.last().expect("控えが無い");
    assert_eq!(last.direction, Direction::Down);
    assert_eq!(last.outcome, Outcome::Done);
}

#[tokio::test]
async fn a_cancelled_download_leaves_no_local_file() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let remote = fresh("engine-down-cancelled");
    engine
        .upload_bytes(Actor::Human, &remote, &payload(BIG))
        .await
        .expect("元のファイルを置けない");
    let landing = tempfile::tempdir().expect("一時ディレクトリ");
    let local = landing.path().join("down.bin");

    let moved = engine
        .download_file_watched(
            &remote,
            &local,
            OnConflict::Refuse,
            &cancelling_after_first_chunk(),
        )
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    assert!(
        names_in(landing.path()).is_empty(),
        "取り消したのに手元に残っている: {:?}",
        names_in(landing.path())
    );
}

#[tokio::test]
async fn a_cancelled_overwrite_keeps_the_local_file_as_it_was() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let remote = fresh("engine-down-kept");
    engine
        .upload_bytes(Actor::Human, &remote, &payload(BIG))
        .await
        .expect("元のファイルを置けない");
    let landing = tempfile::tempdir().expect("一時ディレクトリ");
    let local = landing.path().join("down.bin");
    std::fs::write(&local, b"what the person had").expect("手元に書けない");

    let moved = engine
        .download_file_watched(
            &remote,
            &local,
            OnConflict::Overwrite,
            &cancelling_after_first_chunk(),
        )
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    assert_eq!(
        std::fs::read(&local).expect("読めない"),
        b"what the person had"
    );
    assert_eq!(names_in(landing.path()), vec!["down.bin"]);
}

#[tokio::test]
async fn a_download_that_fails_on_the_server_leaves_no_local_file() {
    if !server_is_up().await {
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = connected(&dir).await;
    let landing = tempfile::tempdir().expect("一時ディレクトリ");
    let local = landing.path().join("down.bin");

    let result = engine
        .download_file_watched(&fresh("not-there"), &local, OnConflict::Refuse, &quiet())
        .await;

    assert!(
        matches!(result, Err(EngineError::Ssh(SshError::NoSuchPath(_)))),
        "{result:?}"
    );
    assert!(names_in(landing.path()).is_empty());
}
