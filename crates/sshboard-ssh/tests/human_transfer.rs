//! 人の画面の転送（進み具合と取り消し）を実機で。
//!
//! **サーバーが無い環境でも走ります。**建てるには `sh tools/test-server/up.sh`。
//!
//! 見張るのは 3 つです。
//!
//! - 取り消した上げ方が、**宛先の名前に途中までのファイルを残さない**
//! - 進み具合が、最後に全体の大きさへ届く
//! - 帯には、今までと同じ 1 行が出る

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sshboard_band::{Actor, Band};
use sshboard_diag::Diagnostics;
use sshboard_ssh::{Auth, CancelFlag, Moved, SshError, SshSession, Target, TransferWatch};

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";
const DIR: &str = "/home/probe/upload";

/// 1 回では送り切れない大きさ（取り消しを途中で効かせるため）。
const BIG: usize = 1024 * 1024;

fn target(pinned: Option<&str>) -> Target {
    Target {
        id: Some("local".into()),
        host: HOST.to_owned(),
        port: PORT,
        user: USER.to_owned(),
        pinned_fingerprint: pinned.map(str::to_owned),
        known_hosts: String::new(),
        // **AI は書けないまま。**人の転送は囲いと無関係に通ることも、ここで確かめています。
        write_scope: sshboard_ssh::WriteScope::default(),
    }
}

async fn server_is_up() -> bool {
    let up = tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok();
    if !up {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
    }
    up
}

static FINGERPRINT: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

async fn session_with(band: Band) -> SshSession {
    let fingerprint = FINGERPRINT
        .get_or_init(|| async {
            match SshSession::connect(
                &target(None),
                &Auth::Agent,
                Band::new(),
                &Diagnostics::new(),
            )
            .await
            {
                Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
                Ok(_) => panic!("初見のホストを通している"),
                Err(other) => panic!("繋げません: {other}"),
            }
        })
        .await;
    let session = SshSession::connect(
        &target(Some(fingerprint)),
        &Auth::Agent,
        band,
        &Diagnostics::new(),
    )
    .await
    .expect("登録済みの指紋で繋がらない");
    session
        .ensure_dir(Actor::Human, DIR)
        .await
        .expect("ディレクトリを作れない");
    session
}

async fn session() -> SshSession {
    session_with(Band::new()).await
}

/// ほかの試験とぶつからない名前。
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

/// 届いた進み具合（済んだ分と全体）の控え。
type Seen = Arc<Mutex<Vec<(u64, Option<u64>)>>>;

/// 進み具合を控える見張り。
fn recording() -> (TransferWatch, CancelFlag, Seen) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let cancel = CancelFlag::new();
    let sink = Arc::clone(&seen);
    let watch = TransferWatch::new(cancel.clone(), move |done, total| {
        sink.lock().expect("毒").push((done, total));
    });
    (watch, cancel, seen)
}

/// 最初の 1 区切りが届いたら取り消す見張り。
fn cancelling_after_first_chunk() -> TransferWatch {
    let cancel = CancelFlag::new();
    let flag = cancel.clone();
    TransferWatch::new(cancel, move |done, _| {
        if done > 0 {
            flag.cancel();
        }
    })
}

/// そのディレクトリに、仮の名前が残っていないこと。
async fn no_leftovers(session: &SshSession) {
    let names: Vec<String> = session
        .list_dir(Actor::Human, DIR)
        .await
        .expect("一覧を読めない")
        .into_iter()
        .map(|entry| entry.name)
        .filter(|name| name.starts_with(".sshboard-"))
        .collect();
    assert!(names.is_empty(), "仮のファイルが残っている: {names:?}");
}

// 仮の名前を数える試験どうしが、互いの途中を見ないように 1 本ずつ走らせます。
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn an_upload_lands_byte_for_byte_and_reports_progress_up_to_the_total() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("whole");
    let bytes = payload(BIG);
    let (watch, _cancel, seen) = recording();

    let moved = session
        .upload_from(&path, &mut bytes.as_slice(), BIG as u64, &watch)
        .await
        .expect("上げられない");

    assert_eq!(moved, Moved::All(BIG as u64));
    let back = session
        .read_file(Actor::Human, &path)
        .await
        .expect("読み戻せない");
    assert!(back == bytes, "上げたものと読み戻したものが違う");
    let seen = seen.lock().expect("毒").clone();
    assert!(seen.len() > 1, "進み具合が 1 回しか届いていない: {seen:?}");
    assert_eq!(seen.last(), Some(&(BIG as u64, Some(BIG as u64))));
    assert!(
        seen.windows(2).all(|pair| pair[0].0 <= pair[1].0),
        "進み具合が戻っている"
    );
    no_leftovers(&session).await;
}

#[tokio::test]
async fn a_cancelled_upload_leaves_nothing_at_the_destination_name() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("cancelled");
    let bytes = payload(BIG);
    let watch = cancelling_after_first_chunk();

    let moved = session
        .upload_from(&path, &mut bytes.as_slice(), BIG as u64, &watch)
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    let after = session.read_file(Actor::Human, &path).await;
    assert!(after.is_err(), "取り消したのに、宛先の名前にファイルが在る");
    no_leftovers(&session).await;
}

#[tokio::test]
async fn a_cancelled_upload_over_an_existing_file_keeps_the_old_content() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("kept");
    session
        .upload(Actor::Human, &path, b"the old content")
        .await
        .expect("元のファイルを置けない");
    let bytes = payload(BIG);
    let watch = cancelling_after_first_chunk();

    let moved = session
        .upload_from(&path, &mut bytes.as_slice(), BIG as u64, &watch)
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    let after = session
        .read_file(Actor::Human, &path)
        .await
        .expect("元のファイルが消えている");
    assert_eq!(after, b"the old content", "元の中身が変わっている");
    no_leftovers(&session).await;
}

#[tokio::test]
async fn an_upload_cancelled_before_it_starts_touches_nothing() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("never");
    let (watch, cancel, seen) = recording();
    cancel.cancel();

    let moved = session
        .upload_from(&path, &mut payload(16).as_slice(), 16, &watch)
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    assert!(seen.lock().expect("毒").is_empty());
    assert!(session.read_file(Actor::Human, &path).await.is_err());
    no_leftovers(&session).await;
}

#[tokio::test]
async fn an_upload_over_an_existing_file_replaces_it_and_keeps_its_permissions() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("mode");
    session
        .upload(Actor::Human, &path, b"old")
        .await
        .expect("元のファイルを置けない");
    session
        .set_permissions(Actor::Human, &path, 0o600)
        .await
        .expect("権限を変えられない");
    let (watch, _cancel, _seen) = recording();

    session
        .upload_from(&path, &mut b"new content".as_slice(), 11, &watch)
        .await
        .expect("上げられない");

    let back = session
        .read_file(Actor::Human, &path)
        .await
        .expect("読み戻せない");
    assert_eq!(back, b"new content");
    let facts = session.stat(Actor::Human, &path).await.expect("見られない");
    assert_eq!(facts.permissions.as_deref(), Some("0600"));
    no_leftovers(&session).await;
}

#[tokio::test]
async fn an_upload_onto_a_link_writes_through_it_as_before() {
    // 人は普通の SFTP クライアントとして使えること。リンクを普通のファイルに置き換えない。
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let real = fresh("real");
    let link = fresh("link");
    session
        .upload(Actor::Human, &real, b"old")
        .await
        .expect("元のファイルを置けない");
    let made = session
        .exec(
            Actor::Human,
            &format!(
                "ln -s {} {}",
                sshboard_ssh::quote(&real),
                sshboard_ssh::quote(&link)
            ),
        )
        .await
        .expect("リンクを作れない");
    assert!(made.succeeded(), "{}", made.err);
    let (watch, _cancel, _seen) = recording();

    let moved = session
        .upload_from(&link, &mut b"through the link".as_slice(), 16, &watch)
        .await
        .expect("上げられない");

    assert_eq!(moved, Moved::All(16));
    let target = session
        .read_file(Actor::Human, &real)
        .await
        .expect("読み戻せない");
    assert_eq!(target, b"through the link", "リンクの先へ書けていない");
    let still = session
        .exec(
            Actor::Human,
            &format!("test -L {}", sshboard_ssh::quote(&link)),
        )
        .await
        .expect("確かめられない");
    assert!(
        still.succeeded(),
        "リンクが普通のファイルに置き換わっている"
    );
    no_leftovers(&session).await;
}

/// ほかの利用者が持ち主で、グループで書けるファイル（テスト用サーバーが用意している）。
const SHARED: &str = "/srv/shared/service.conf";

/// 持ち主・グループ・権限。
async fn identity(session: &SshSession, path: &str) -> (Option<u32>, Option<u32>, Option<String>) {
    let facts = session.stat(Actor::Human, path).await.expect("見られない");
    (facts.uid, facts.gid, facts.permissions)
}

/// 古いテスト用サーバーには、この置き場が無い（`up.sh` で建て直すと出来る）。
async fn shared_fixture_is_there(session: &SshSession) -> bool {
    let there = session.stat(Actor::Human, SHARED).await.is_ok();
    if !there {
        println!(
            "{SHARED} が在りません。sh tools/test-server/up.sh で建て直してください（飛ばします）"
        );
    }
    there
}

#[tokio::test]
async fn overwriting_a_file_owned_by_someone_else_keeps_its_owner_group_and_mode() {
    // サービスの利用者が持ち主で、グループで書ける設定ファイル。入れ替えると持ち主が
    // 繋いでいる利用者に変わり、サービスが読めなく（書けなく）なることがある。
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    if !shared_fixture_is_there(&session).await {
        return;
    }
    let before = identity(&session, SHARED).await;
    let me = identity(&session, DIR).await;
    assert_ne!(
        before.0, me.0,
        "置き場の持ち主が、繋いでいる利用者と同じになっている"
    );
    let content = format!("rewritten at {}\n", fresh("stamp"));
    let (watch, _cancel, _seen) = recording();

    let moved = session
        .upload_from(
            SHARED,
            &mut content.as_bytes(),
            content.len() as u64,
            &watch,
        )
        .await
        .expect("上げられない");

    assert_eq!(moved, Moved::All(content.len() as u64));
    let back = session
        .read_file(Actor::Human, SHARED)
        .await
        .expect("読み戻せない");
    assert_eq!(back, content.as_bytes());
    assert_eq!(
        identity(&session, SHARED).await,
        before,
        "持ち主・グループ・権限が変わっている"
    );
    assert_eq!(before.2.as_deref(), Some("0664"));
}

#[tokio::test]
async fn a_file_owned_by_someone_else_is_written_to_the_end_even_if_cancelled() {
    // その場で書く道。途中でやめると壊れたファイルが残るので、最後まで書く。
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    if !shared_fixture_is_there(&session).await {
        return;
    }
    let before = identity(&session, SHARED).await;
    let bytes = payload(BIG);
    let watch = cancelling_after_first_chunk();

    let moved = session
        .upload_from(SHARED, &mut bytes.as_slice(), BIG as u64, &watch)
        .await
        .expect("上げられない");

    assert_eq!(moved, Moved::All(BIG as u64));
    let back = session
        .read_file(Actor::Human, SHARED)
        .await
        .expect("読み戻せない");
    assert!(back == bytes, "途中までしか書けていない");
    assert_eq!(identity(&session, SHARED).await, before);
}

#[tokio::test]
async fn overwriting_my_own_file_keeps_a_group_that_is_not_my_default_one() {
    // 持ち主は自分だが、グループを共有のものに変えてあるファイル。
    // 仮の名前から入れ替えても、グループが自分の既定のものへ戻らないこと。
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    if !shared_fixture_is_there(&session).await {
        return;
    }
    let path = fresh("grouped");
    session
        .upload(Actor::Human, &path, b"the old content")
        .await
        .expect("元のファイルを置けない");
    let regrouped = session
        .exec(
            Actor::Human,
            &format!(
                "chgrp shared {0} && chmod 664 {0}",
                sshboard_ssh::quote(&path)
            ),
        )
        .await
        .expect("グループを変えられない");
    assert!(regrouped.succeeded(), "{}", regrouped.err);
    let before = identity(&session, &path).await;
    let mine = identity(&session, DIR).await;
    assert_ne!(before.1, mine.1, "グループが変わっていない（試験の前提）");

    // 取り消しても、元の中身のまま（仮の名前の道を通っている証拠）。
    let cancelled = session
        .upload_from(
            &path,
            &mut payload(BIG).as_slice(),
            BIG as u64,
            &cancelling_after_first_chunk(),
        )
        .await
        .expect("取り消しは失敗ではない");
    assert_eq!(cancelled, Moved::Cancelled);
    let kept = session
        .read_file(Actor::Human, &path)
        .await
        .expect("読めない");
    assert_eq!(kept, b"the old content");

    let (watch, _cancel, _seen) = recording();
    session
        .upload_from(&path, &mut b"new content".as_slice(), 11, &watch)
        .await
        .expect("上げられない");

    let back = session
        .read_file(Actor::Human, &path)
        .await
        .expect("読めない");
    assert_eq!(back, b"new content");
    assert_eq!(
        identity(&session, &path).await,
        before,
        "持ち主・グループ・権限が変わっている"
    );
    no_leftovers(&session).await;
}

#[tokio::test]
async fn a_download_arrives_byte_for_byte_and_knows_the_total() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("down");
    let bytes = payload(BIG);
    session
        .upload(Actor::Human, &path, &bytes)
        .await
        .expect("元のファイルを置けない");
    let (watch, _cancel, seen) = recording();
    let mut sink: Vec<u8> = Vec::new();

    let moved = session
        .download_into(&path, &mut sink, &watch)
        .await
        .expect("落とせない");

    assert_eq!(moved, Moved::All(BIG as u64));
    assert!(sink == bytes, "落としたものが元と違う");
    let seen = seen.lock().expect("毒").clone();
    assert!(seen.len() > 1, "進み具合が 1 回しか届いていない: {seen:?}");
    assert_eq!(seen.last(), Some(&(BIG as u64, Some(BIG as u64))));
}

#[tokio::test]
async fn a_cancelled_download_stops_part_way() {
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let session = session().await;
    let path = fresh("down-cancelled");
    session
        .upload(Actor::Human, &path, &payload(BIG))
        .await
        .expect("元のファイルを置けない");
    let watch = cancelling_after_first_chunk();
    let mut sink: Vec<u8> = Vec::new();

    let moved = session
        .download_into(&path, &mut sink, &watch)
        .await
        .expect("取り消しは失敗ではない");

    assert_eq!(moved, Moved::Cancelled);
    assert!(sink.len() < BIG, "取り消したのに最後まで落としている");
}

#[tokio::test]
async fn a_missing_file_is_named_instead_of_a_bare_failure() {
    if !server_is_up().await {
        return;
    }
    let session = session().await;
    let (watch, _cancel, _seen) = recording();
    let mut sink: Vec<u8> = Vec::new();

    let result = session
        .download_into(&fresh("not-there"), &mut sink, &watch)
        .await;

    assert!(
        matches!(
            result,
            Err(sshboard_ssh::MoveError::Server(SshError::NoSuchPath(_)))
        ),
        "{result:?}"
    );
}

#[tokio::test]
async fn the_band_carries_the_same_line_as_before_and_it_is_the_person() {
    // 帯の 1 行は、丸ごと上げていた頃と同じ形であること。
    if !server_is_up().await {
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().await;
    let band = Band::new();
    let session = session_with(band.clone()).await;
    let mut watching = band.subscribe();
    let path = fresh("band");
    let wanted = format!("upload {path} (4 bytes)");
    let (watch, _cancel, _seen) = recording();

    let uploading = {
        let path = path.clone();
        tokio::spawn(async move {
            session
                .upload_from(&path, &mut b"seen".as_slice(), 4, &watch)
                .await
        })
    };

    let event = tokio::time::timeout(std::time::Duration::from_secs(10), watching.recv())
        .await
        .expect("帯へ出ていない")
        .expect("帯が閉じている");
    assert_eq!(event.line().actor(), Actor::Human);
    assert_eq!(event.line().text(), wanted);
    event.ack();
    let moved = uploading.await.expect("パニック").expect("上げられない");
    assert_eq!(moved, Moved::All(4));
}

#[test]
fn a_cancel_flag_is_seen_by_every_copy() {
    let flag = CancelFlag::new();
    let copy = flag.clone();
    assert!(!copy.is_cancelled());

    flag.cancel();

    assert!(copy.is_cancelled());
}

#[tokio::test]
async fn waiting_on_a_cancel_flag_wakes_when_it_is_cancelled() {
    let flag = CancelFlag::new();
    let waiting = {
        let flag = flag.clone();
        tokio::spawn(async move { flag.cancelled().await })
    };

    flag.cancel();

    tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("取り消したのに起きない")
        .expect("パニック");
}

/// **同じ新しい場所を、何人かが同時に作っても、誰も失敗しない**（2026-12-16）。
///
/// 作る前に「無い」と見て、作るまでのあいだに別の誰かが作ると、
/// SFTP は `Failure` としか返しません。CI でまっさらなサーバーを建てたとき、
/// 同時に走る試験 3 本がこれで落ちました。**在ってほしい場所が在れば、それは成功です。**
#[tokio::test]
async fn making_the_same_new_directory_at_once_succeeds_for_everyone() {
    if !server_is_up().await {
        return;
    }
    let base = fresh("together");
    let leaf = format!("{base}/a/b");
    let (one, two, three, four) = (
        session().await,
        session().await,
        session().await,
        session().await,
    );

    let results = tokio::join!(
        one.ensure_dir(Actor::Human, &leaf),
        two.ensure_dir(Actor::Human, &leaf),
        three.ensure_dir(Actor::Human, &leaf),
        four.ensure_dir(Actor::Human, &leaf),
    );

    for (n, result) in [results.0, results.1, results.2, results.3]
        .into_iter()
        .enumerate()
    {
        if let Err(error) = result {
            panic!("{n} 本目が、ほかの誰かが作った場所で失敗しました: {error}");
        }
    }
}
