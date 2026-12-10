//! **保存したパスワードを AI が使う口を、実機で。**サーバーが無い環境では飛ばします。
//!
//! 建てるには `sh tools/test-server/up.sh`。
//!
//! 見張るのは、
//!
//! 1. 人が画面で［使う］と答えたら、AI の握る端末へ打たれる（AI への返事に中身は無い）
//! 2. **返ってきた字は、AI が読む所にも、画面の描き直しにも出ない**
//! 3. 帯と診断に、題と打つ先と「誰の許可か」は残り、**中身は残らない**
//! 4. 人が断ったら打たない・答えが無ければ打たず、問いを下ろす
//! 5. 入れ物が閉じていたら通さない（問いは残り、開ければ通る）
//! 6. 待っているあいだに人が端末を取り返したら、許可が出ても打たない
//! 7. 出先の 6 桁（パスワード用）で打てる。**実行用の 6 桁では打てない**。
//!    入れ物が閉じていたら断り、6 桁は使わない
//! 8. パスワード待ちの操作の問いには、人が欄に打ったのと同じ形で答える（出先からは不可）
//!
//! **出てくるパスワードは、見て分かる偽物です。**

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_diag::Diagnostics;
use sshboard_engine::{
    Engine, EngineError, LoginApproval, LoginApprovedBy, LoginTarget, LoginTargetKind,
    RemotePurpose, SavedLogins,
};
use sshboard_ssh::{Auth, SshError, SshSession, Target, WriteScope};
use sshboard_stream::{OutputStream, MASK};

mod common;
use common::logins::{FakeLogins, FAKE_PASSWORD};

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";
const TITLE: &str = "staging db";
const NOW: u64 = 1_234_567_890;

async fn server_is_up() -> bool {
    tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok()
}

macro_rules! needs_server {
    () => {
        if !server_is_up().await {
            println!("テスト用サーバーが建っていません（想定内・飛ばします）");
            return;
        }
    };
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

async fn registry(dir: &tempfile::TempDir, extra: &str) -> PathBuf {
    let path = dir.path().join("connections.toml");
    let toml = format!(
        "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
         host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\n\
         fingerprint = \"{}\"\n{extra}",
        known_fingerprint().await
    );
    std::fs::write(&path, toml).expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n\
         [[operation]]\nid = \"who-root\"\nrun = \"sudo whoami\"\n\
         description = \"上げられるかを見るだけ\"\nmax_per_hour = 5\nremote = true\n",
    )
    .expect("操作の一覧を書けない");
    path
}

struct Desk {
    _dir: tempfile::TempDir,
    engine: Arc<Engine>,
    logins: Arc<FakeLogins>,
    band: Band,
    diag: Diagnostics,
}

/// 繋いで、パスワード管理（偽）を繋いだ実行体。
async fn desk(logins: FakeLogins, extra: &str) -> Desk {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let band = Band::new();
    let diag = Diagnostics::new();
    let engine = Arc::new(Engine::with_diagnostics(
        band.clone(),
        Arc::new(OutputStream::new()),
        registry(&dir, extra).await,
        diag.clone(),
    ));
    let logins = Arc::new(logins);
    engine.set_saved_logins(Arc::clone(&logins) as Arc<dyn SavedLogins>);
    engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    Desk {
        _dir: dir,
        engine,
        logins,
        band,
        diag,
    }
}

/// AI に端末を開かせて、その番号を返す。
async fn ai_console(engine: &Engine) -> u64 {
    let _ = engine.console_open(Actor::Ai, None, 80, 24).await;
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");
    engine
        .console_open(Actor::Ai, None, 80, 24)
        .await
        .expect("許可したのに開けない");
    let mine = engine
        .console_list()
        .await
        .into_iter()
        .find(|held| held.holder == Actor::Ai)
        .expect("AI の端末が無い");
    mine.id
}

/// 端末の出力に `wanted` が出るまで待つ。
async fn until_tail_has(engine: &Engine, id: u64, wanted: &str) -> String {
    let mut tail = String::new();
    for _ in 0..80 {
        tail = engine.console_tail_of(id).await.unwrap_or_default();
        if tail.contains(wanted) {
            return tail;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("`{wanted}` が出ない。出ているもの: {tail}");
}

/// 問いが画面に出るまで待つ。
async fn until_asked(engine: &Engine) -> sshboard_engine::LoginUseAsk {
    for _ in 0..80 {
        if let Some(ask) = engine.login_use_request() {
            return ask;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("問いが画面に出ない");
}

fn console_target(id: u64, submit: bool) -> LoginTarget {
    LoginTarget::Console {
        id: Some(id),
        on: None,
        submit,
    }
}

fn on_screen(secs: u64) -> LoginApproval {
    LoginApproval::Screen {
        how_long: Duration::from_secs(secs),
    }
}

/// 使う呼びを、別の仕事として走らせる（人が答えるまで戻らないため）。
fn using(
    engine: &Arc<Engine>,
    target: LoginTarget,
    approval: LoginApproval,
) -> tokio::task::JoinHandle<Result<sshboard_engine::LoginUsed, EngineError>> {
    let engine = Arc::clone(engine);
    tokio::spawn(async move { engine.use_saved_login(TITLE, target, approval).await })
}

/// 帯に出た行を全部。
async fn band_lines(seen: &mut sshboard_band::Subscriber) -> Vec<String> {
    let mut lines = Vec::new();
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_millis(200), seen.recv()).await {
        lines.push(event.line().text().to_owned());
    }
    lines
}

fn diag_text(diag: &Diagnostics) -> String {
    format!("{:?}", diag.recent(500))
}

#[tokio::test]
async fn approved_on_screen_it_is_typed_where_the_ai_holds_and_the_ai_gets_no_value() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;
    // **端末を開いたあとで帯を読み始める**（受け取りを返さない読み手が居ると、開く所が待たされる）。
    let mut seen = desk.band.subscribe();
    // 打たれた字を返さずに読み、長さだけを言う（中身は出さない）。
    desk.engine
        .console_type_into(Actor::Ai, id, b"read -rs GOT; echo \"got=${#GOT}\"\r")
        .await
        .expect("打てない");
    tokio::time::sleep(Duration::from_millis(300)).await;

    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    let ask = until_asked(&desk.engine).await;
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("人が答えられない");
    let used = waiting.await.expect("落ちた").expect("打てなかった");

    // 問い: 題と打つ先が出て、中身は出ない。
    assert_eq!(ask.title, TITLE);
    assert_eq!(ask.target, LoginTargetKind::Console);
    assert_eq!(ask.connection, "local");
    assert_eq!(ask.console, Some(id));
    assert!(ask.submit);
    assert!(!format!("{ask:?}").contains(FAKE_PASSWORD));
    // 返事: 打ったことと、誰の許可か。中身も長さも無い。
    assert_eq!(used.approved_by, LoginApprovedBy::Screen);
    assert_eq!(used.console, Some(id));
    assert!(used.submitted);
    let answer = format!("{used:?}");
    assert!(
        !answer.contains(FAKE_PASSWORD),
        "返事に中身が出た: {answer}"
    );
    assert!(
        !answer.contains(&FAKE_PASSWORD.len().to_string()),
        "返事に長さが出た: {answer}"
    );
    // 本当に、その端末へ打たれた（相手が数えた長さで確かめる）。
    let tail = until_tail_has(&desk.engine, id, &format!("got={}", FAKE_PASSWORD.len())).await;
    assert!(!tail.contains(FAKE_PASSWORD), "AI が読む所に出た: {tail}");
    assert!(
        desk.engine.login_use_request().is_none(),
        "問いが残っている"
    );
    // 帯と診断: 題・打つ先・誰の許可か。中身は無い。
    let lines = band_lines(&mut seen).await;
    let line = lines
        .iter()
        .find(|line| line.contains("use_saved_login"))
        .unwrap_or_else(|| panic!("帯に残っていない: {lines:?}"));
    assert!(line.contains(TITLE), "{line}");
    assert!(line.contains(&format!("#{id}")), "{line}");
    assert!(line.contains("local"), "{line}");
    assert!(line.contains("画面で許可"), "{line}");
    for kept in [lines.join("\n"), diag_text(&desk.diag)] {
        assert!(!kept.contains(FAKE_PASSWORD), "記録に中身が残った: {kept}");
    }
}

#[tokio::test]
async fn what_the_remote_echoes_back_is_masked_wherever_it_can_be_read() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;
    // 行の編集を切って、打った字がそのまま返ってくるようにする（エコーあり）。
    desk.engine
        .console_type_into(Actor::Ai, id, b"exec cat\r")
        .await
        .expect("打てない");
    tokio::time::sleep(Duration::from_millis(400)).await;

    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("人が答えられない");
    waiting.await.expect("落ちた").expect("打てなかった");

    // tty のエコーと、cat の写しで、2 回返ってくる。どちらも印になる。
    let tail = until_tail_has(&desk.engine, id, MASK).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let tail = desk.engine.console_tail_of(id).await.unwrap_or(tail);
    assert!(!tail.contains(FAKE_PASSWORD), "AI が読む所に出た: {tail}");
    let stream = desk
        .engine
        .console_stream(id)
        .await
        .expect("端末の出力が無い");
    let raw = String::from_utf8_lossy(&stream.raw_tail()).into_owned();
    assert!(!raw.contains(FAKE_PASSWORD), "画面の描き直しに出た: {raw}");
    assert!(raw.contains(MASK), "{raw}");
}

#[tokio::test]
async fn declined_or_unanswered_nothing_is_typed_and_the_question_comes_down() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = desk.engine.console_tail_of(id).await.unwrap_or_default();

    // 断る。
    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    desk.engine
        .answer_login_use(Actor::Human, false)
        .await
        .expect("人が答えられない");
    let declined = waiting.await.expect("落ちた");
    // 答えない。
    let unanswered = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            LoginApproval::Screen {
                how_long: Duration::from_millis(150),
            },
        )
        .await;

    assert!(
        matches!(declined, Err(EngineError::SavedLoginDeclined)),
        "{declined:?}"
    );
    assert!(
        matches!(unanswered, Err(EngineError::SavedLoginNoAnswer)),
        "{unanswered:?}"
    );
    assert!(
        desk.engine.login_use_request().is_none(),
        "答えの無い問いが、画面に残っている"
    );
    // **あとから押しても、打たれない**（待っている呼びが、もう居ない）。
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("人が答えられない");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(desk.logins.revealed(), 0, "断ったのにパスワードを開いた");
    let after = desk.engine.console_tail_of(id).await.unwrap_or_default();
    assert_eq!(before, after, "何かが端末へ打たれた");
}

#[tokio::test]
async fn a_locked_vault_keeps_the_question_up_until_the_person_opens_it() {
    needs_server!();
    let desk = desk(FakeLogins::locked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;

    let waiting = using(&desk.engine, console_target(id, false), on_screen(10));
    until_asked(&desk.engine).await;
    let while_locked = desk.engine.answer_login_use(Actor::Human, true).await;
    let still_asked = desk.engine.login_use_request().is_some();
    let revealed_while_locked = desk.logins.revealed();
    // 人が、その場で開ける。
    desk.logins.set_unlocked(true);
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("開けたのに通らない");
    let used = waiting.await.expect("落ちた");

    assert!(
        matches!(while_locked, Err(EngineError::SavedLoginLocked)),
        "{while_locked:?}"
    );
    assert!(still_asked, "閉じていると言っただけで、問いが消えた");
    assert_eq!(revealed_while_locked, 0, "閉じているのに開いた");
    assert!(used.is_ok(), "{used:?}");
    assert_eq!(desk.logins.revealed(), 1);
}

#[tokio::test]
async fn if_the_person_takes_the_console_back_while_asked_nothing_is_typed() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;

    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    desk.engine
        .console_take(Actor::Human, Some("local"))
        .await
        .expect("人が取り返せない");
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("人が答えられない");
    let refused = waiting.await.expect("落ちた");

    assert!(refused.is_err(), "人の端末へ打った: {refused:?}");
    assert_eq!(desk.logins.revealed(), 0, "打たないのにパスワードを開いた");
}

fn password_key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"abcdefghijklmnopqrst".to_vec())
}

fn run_key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"12345678901234567890".to_vec())
}

async fn paired(engine: &Engine) {
    engine
        .set_remote_key_for(RemotePurpose::Run, Some(run_key()))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Password, Some(password_key()))
        .await;
}

fn away(code: String) -> LoginApproval {
    LoginApproval::Away {
        code,
        unix_secs: NOW,
    }
}

#[tokio::test]
async fn from_away_only_the_password_code_types_it_and_the_band_says_so() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    paired(&desk.engine).await;
    let id = ai_console(&desk.engine).await;
    // **端末を開いたあとで帯を読み始める**（受け取りを返さない読み手が居ると、開く所が待たされる）。
    let mut seen = desk.band.subscribe();
    desk.engine
        .console_type_into(Actor::Ai, id, b"read -rs GOT; echo \"got=${#GOT}\"\r")
        .await
        .expect("打てない");
    tokio::time::sleep(Duration::from_millis(300)).await;

    // 実行用の 6 桁では打てない。
    let with_run_code = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(run_key().code_at(NOW)),
        )
        .await;
    let revealed_after_wrong = desk.logins.revealed();
    // パスワード用の 6 桁で打てる。画面には、問いを出さない。
    let used = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(password_key().code_at(NOW)),
        )
        .await
        .expect("パスワード用の 6 桁で打てない");

    assert!(
        matches!(
            with_run_code,
            Err(EngineError::SavedLoginAwayRefused { .. })
        ),
        "実行用の 6 桁で打てた: {with_run_code:?}"
    );
    assert_eq!(
        revealed_after_wrong, 0,
        "通していないのにパスワードを開いた"
    );
    assert_eq!(used.approved_by, LoginApprovedBy::Away);
    until_tail_has(&desk.engine, id, &format!("got={}", FAKE_PASSWORD.len())).await;
    let lines = band_lines(&mut seen).await;
    let line = lines
        .iter()
        .find(|line| line.contains("use_saved_login"))
        .unwrap_or_else(|| panic!("帯に残っていない: {lines:?}"));
    assert!(line.contains("出先"), "{line}");
    assert!(line.contains(TITLE), "{line}");
    assert!(!lines.join("\n").contains(FAKE_PASSWORD));
    // 同じ 6 桁は、もう通らない。
    let again = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(password_key().code_at(NOW)),
        )
        .await;
    assert!(again.is_err(), "同じ 6 桁が 2 回通った");
}

#[tokio::test]
async fn from_away_a_locked_vault_refuses_and_does_not_spend_the_code() {
    needs_server!();
    let desk = desk(FakeLogins::locked(&[TITLE]), "").await;
    paired(&desk.engine).await;
    let id = ai_console(&desk.engine).await;
    let code = password_key().code_at(NOW);

    let while_locked = desk
        .engine
        .use_saved_login(TITLE, console_target(id, false), away(code.clone()))
        .await;
    desk.logins.set_unlocked(true);
    let once_open = desk
        .engine
        .use_saved_login(TITLE, console_target(id, false), away(code))
        .await;

    let said = while_locked.expect_err("閉じているのに打った").to_string();
    assert!(said.contains("閉じています"), "{said}");
    assert!(said.contains("出先からは開けられません"), "{said}");
    assert!(
        once_open.is_ok(),
        "閉じていて断ったときに、6 桁を使ってしまった: {once_open:?}"
    );
}

#[tokio::test]
async fn a_password_question_of_an_operation_is_answered_as_if_the_person_typed_it() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "become = \"ask\"\n").await;
    paired(&desk.engine).await;
    let mut seen = desk.band.subscribe();
    let asked = desk.engine.run_operation(Actor::Ai, "who-root").await;
    assert!(
        matches!(
            asked,
            Err(EngineError::OperationApprovalNeeded {
                needs_secret: true,
                ..
            })
        ),
        "パスワード待ちの問いになっていない: {asked:?}"
    );

    // 出先からは、通さない。
    let from_away = desk
        .engine
        .use_saved_login(
            TITLE,
            LoginTarget::Operation,
            away(password_key().code_at(NOW)),
        )
        .await;
    let still_waiting = desk.engine.operation_request().is_some();
    // 画面の人が確かめて、通す。
    let waiting = using(&desk.engine, LoginTarget::Operation, on_screen(10));
    let ask = until_asked(&desk.engine).await;
    desk.engine
        .answer_login_use(Actor::Human, true)
        .await
        .expect("人が答えられない");
    let used = waiting.await.expect("落ちた").expect("通らなかった");

    assert!(
        matches!(from_away, Err(EngineError::SavedLoginAwayRefused { .. })),
        "出先から、パスワードの要る操作を許可できた: {from_away:?}"
    );
    assert!(still_waiting, "断ったのに、操作の問いを消した");
    assert_eq!(ask.target, LoginTargetKind::Operation);
    assert_eq!(ask.operation.as_deref(), Some("who-root"));
    assert!(
        ask.runs
            .as_deref()
            .is_some_and(|runs| runs.contains("sudo")),
        "何が走るのかが、問いに無い: {ask:?}"
    );
    assert_eq!(used.operation.as_deref(), Some("who-root"));
    assert!(
        desk.engine.operation_request().is_none(),
        "操作の問いが残っている"
    );
    let answer = desk
        .engine
        .last_operation_answer()
        .await
        .expect("答えが残っていない");
    assert!(answer.approved, "許可になっていない");
    assert!(
        answer.waiting_to_run,
        "許可の札が無い（呼び直しても走らない）"
    );
    let lines = band_lines(&mut seen).await.join("\n");
    assert!(lines.contains("who-root"), "{lines}");
    for kept in [lines, diag_text(&desk.diag)] {
        assert!(!kept.contains(FAKE_PASSWORD), "記録に中身が残った: {kept}");
    }
}
