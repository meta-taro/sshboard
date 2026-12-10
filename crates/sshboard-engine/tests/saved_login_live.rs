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
         description = \"上げられるかを見るだけ\"\nmax_per_hour = 5\nremote = true\n\n\
         [[operation]]\nid = \"id-root\"\nrun = \"sudo id\"\n\
         description = \"上げられるかを見るだけ（2 本目）\"\nmax_per_hour = 5\n",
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

/// **いま出ている問いに**答える（人が、いま見えている窓の釦を押した）。
async fn answer_current(engine: &Engine, allow: bool) -> Result<(), EngineError> {
    let ask_id = engine
        .login_use_request()
        .map(|asked| asked.ask_id)
        .expect("答える問いが、画面に出ていない");
    engine.answer_login_use(Actor::Human, ask_id, allow).await
}

/// 端末に、**字を返さずに読む入力待ち**を出させる（「Password: 」と聞いて、長さだけを言う）。
async fn password_prompt(engine: &Engine, id: u64) {
    engine
        .console_type_into(
            Actor::Ai,
            id,
            b"read -rsp 'Password: ' GOT; echo \"got=${#GOT}\"\r",
        )
        .await
        .expect("打てない");
    for _ in 0..80 {
        let tail = engine.console_tail_of(id).await.unwrap_or_default();
        if tail.trim_end().ends_with("Password:") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("端末がパスワードを聞く所まで進まない");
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
    password_prompt(&desk.engine, id).await;

    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    let ask = until_asked(&desk.engine).await;
    answer_current(&desk.engine, true)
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
    answer_current(&desk.engine, true)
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
    // シェルの入力待ちが出そろってから、比べる元を取る（出かけの出力を「打たれた」と読まない）。
    until_tail_has(&desk.engine, id, "$").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = desk.engine.console_tail_of(id).await.unwrap_or_default();

    // 答えない。
    let unanswered_waiting = using(
        &desk.engine,
        console_target(id, true),
        LoginApproval::Screen {
            how_long: Duration::from_millis(300),
        },
    );
    let gone = until_asked(&desk.engine).await;
    let unanswered = unanswered_waiting.await.expect("落ちた");
    // 断る（断られた頼みはすぐには出し直せないので、こちらを後に）。
    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    answer_current(&desk.engine, false)
        .await
        .expect("人が答えられない");
    let declined = waiting.await.expect("落ちた");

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
    // **あとから押しても、打たれない**（その問いは、もう下りている）。
    let late = desk
        .engine
        .answer_login_use(Actor::Human, gone.ask_id, true)
        .await;
    assert!(
        matches!(late, Err(EngineError::SavedLoginAskChanged)),
        "下りた問いへの答えが通った: {late:?}"
    );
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
    let while_locked = answer_current(&desk.engine, true).await;
    let still_asked = desk.engine.login_use_request().is_some();
    let revealed_while_locked = desk.logins.revealed();
    // 人が、その場で開ける。
    desk.logins.set_unlocked(true);
    answer_current(&desk.engine, true)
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
    answer_current(&desk.engine, true)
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

fn away(code: String, fingerprint: &str) -> LoginApproval {
    LoginApproval::Away {
        code,
        fingerprint: fingerprint.to_owned(),
        unix_secs: NOW,
    }
}

/// 出先の人が読む文の指紋（その頼みが、出先から通る形になっていること）。
async fn fingerprint_for(engine: &Engine, target: LoginTarget) -> String {
    engine
        .away_login_preview(TITLE, target)
        .await
        .expect("出先から使える形になっていない")
        .fingerprint
}

#[tokio::test]
async fn from_away_only_the_password_code_types_it_and_the_band_says_so() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    paired(&desk.engine).await;
    let id = ai_console(&desk.engine).await;
    // **端末を開いたあとで帯を読み始める**（受け取りを返さない読み手が居ると、開く所が待たされる）。
    let mut seen = desk.band.subscribe();
    password_prompt(&desk.engine, id).await;
    let read = fingerprint_for(&desk.engine, console_target(id, true)).await;

    // 実行用の 6 桁では打てない。
    let with_run_code = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(run_key().code_at(NOW), &read),
        )
        .await;
    let revealed_after_wrong = desk.logins.revealed();
    // パスワード用の 6 桁で打てる。画面には、問いを出さない。
    let used = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(password_key().code_at(NOW), &read),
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
            away(password_key().code_at(NOW), &read),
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
    password_prompt(&desk.engine, id).await;

    // 閉じているあいだは、読む文も出ない（指紋は、どれを渡しても同じ理由で断る）。
    let preview_while_locked = desk
        .engine
        .away_login_preview(TITLE, console_target(id, false))
        .await;
    let while_locked = desk
        .engine
        .use_saved_login(TITLE, console_target(id, false), away(code.clone(), "AAAA"))
        .await;
    desk.logins.set_unlocked(true);
    let read = fingerprint_for(&desk.engine, console_target(id, false)).await;
    let once_open = desk
        .engine
        .use_saved_login(TITLE, console_target(id, false), away(code, &read))
        .await;

    assert!(
        preview_while_locked.is_err(),
        "閉じているのに、出先から使えると言った"
    );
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
            away(password_key().code_at(NOW), "AAAA"),
        )
        .await;
    let still_waiting = desk.engine.operation_request().is_some();
    // 画面の人が確かめて、通す。
    let waiting = using(&desk.engine, LoginTarget::Operation, on_screen(10));
    let ask = until_asked(&desk.engine).await;
    answer_current(&desk.engine, true)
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

/// 別の題で、使う呼びを走らせる。
fn using_title(
    engine: &Arc<Engine>,
    title: &'static str,
    target: LoginTarget,
    approval: LoginApproval,
) -> tokio::task::JoinHandle<Result<sshboard_engine::LoginUsed, EngineError>> {
    let engine = Arc::clone(engine);
    tokio::spawn(async move { engine.use_saved_login(title, target, approval).await })
}

/// 問いを出して、人が断る。
async fn asked_and_declined(desk: &Desk, title: &'static str, id: u64) {
    let waiting = using_title(
        &desk.engine,
        title,
        console_target(id, false),
        on_screen(10),
    );
    until_asked(&desk.engine).await;
    answer_current(&desk.engine, false)
        .await
        .expect("人が答えられない");
    let declined = waiting.await.expect("落ちた");
    assert!(
        matches!(declined, Err(EngineError::SavedLoginDeclined)),
        "{declined:?}"
    );
}

#[tokio::test]
async fn an_answer_meant_for_an_earlier_question_does_not_pass_a_later_one() {
    // 前の問い（題 A）が時間切れで下りた直後に、AI が別の問い（題 B）を出す。
    // 人が A の窓で押した［使う］が遅れて届いても、**B は通らない。**
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE, "another entry"]), "").await;
    let id = ai_console(&desk.engine).await;
    until_tail_has(&desk.engine, id, "$").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = desk.engine.console_tail_of(id).await.unwrap_or_default();

    let first = using(
        &desk.engine,
        console_target(id, true),
        LoginApproval::Screen {
            how_long: Duration::from_millis(300),
        },
    );
    let earlier = until_asked(&desk.engine).await;
    let timed_out = first.await.expect("落ちた");
    let second = using_title(
        &desk.engine,
        "another entry",
        console_target(id, true),
        on_screen(10),
    );
    let later = until_asked(&desk.engine).await;

    let late_yes = desk
        .engine
        .answer_login_use(Actor::Human, earlier.ask_id, true)
        .await;
    let late_no = desk
        .engine
        .answer_login_use(Actor::Human, earlier.ask_id, false)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert!(matches!(timed_out, Err(EngineError::SavedLoginNoAnswer)));
    assert_ne!(earlier.ask_id, later.ask_id, "問いの番号が使い回された");
    for late in [late_yes, late_no] {
        assert!(
            matches!(late, Err(EngineError::SavedLoginAskChanged)),
            "前の問いへの答えが、あとの問いに効いた: {late:?}"
        );
    }
    assert_eq!(
        desk.engine.login_use_request().map(|asked| asked.ask_id),
        Some(later.ask_id),
        "あとの問いが、前の問いへの答えで下りた"
    );
    assert!(
        !second.is_finished(),
        "あとの問いを待つ呼びが、もう戻っている"
    );
    assert_eq!(desk.logins.revealed(), 0, "パスワードを開いた");
    assert_eq!(
        before,
        desk.engine.console_tail_of(id).await.unwrap_or_default(),
        "何かが端末へ打たれた"
    );
    // あとの問いは、その番号でだけ答えられる。
    desk.engine
        .answer_login_use(Actor::Human, later.ask_id, false)
        .await
        .expect("いまの問いに答えられない");
    assert!(matches!(
        second.await.expect("落ちた"),
        Err(EngineError::SavedLoginDeclined)
    ));
}

#[tokio::test]
async fn a_saved_password_used_for_one_run_is_not_remembered_for_the_next() {
    // 人が確かめたのは、その 1 回だけ。**覚えてしまうと、次のパスワードの要る操作が、
    // 確かめの窓なしで走ります。**
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "become = \"ask\"\n").await;
    let _ = desk.engine.run_operation(Actor::Ai, "who-root").await;
    let waiting = using(&desk.engine, LoginTarget::Operation, on_screen(10));
    until_asked(&desk.engine).await;
    answer_current(&desk.engine, true)
        .await
        .expect("人が答えられない");
    waiting.await.expect("落ちた").expect("通らなかった");

    // 同じ接続の、別のパスワードの要る操作。
    let next = desk.engine.run_operation(Actor::Ai, "id-root").await;

    assert!(
        matches!(
            next,
            Err(EngineError::OperationApprovalNeeded {
                needs_secret: true,
                ..
            })
        ),
        "保存したパスワードを覚えていて、次の操作がパスワードを聞かない: {next:?}"
    );
    let said = diag_text(&desk.diag);
    assert!(
        said.contains("AI の頼みで"),
        "診断から、AI の頼みで人が許可したことが読めない: {said}"
    );
    assert!(
        said.contains(TITLE),
        "どの項目を使ったかが、診断に無い: {said}"
    );
    assert!(!said.contains(FAKE_PASSWORD));
}

#[tokio::test]
async fn from_away_the_fingerprint_must_be_the_one_for_what_the_person_read() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    paired(&desk.engine).await;
    let id = ai_console(&desk.engine).await;
    password_prompt(&desk.engine, id).await;
    let code = password_key().code_at(NOW);
    // 人が読んだのは「Enter は押さない」頼み。
    let preview = desk
        .engine
        .away_login_preview(TITLE, console_target(id, false))
        .await
        .expect("出先から使える形になっていない");

    // AI が、読ませたあとで頼みを変える（Enter も押す）。
    let changed = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(code.clone(), &preview.fingerprint),
        )
        .await;
    let missing = desk
        .engine
        .use_saved_login(TITLE, console_target(id, false), away(code.clone(), ""))
        .await;
    let revealed_so_far = desk.logins.revealed();
    // 読んだとおりの頼みなら、同じ 6 桁で通る（断ったときに 6 桁を使っていない）。
    let as_read = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, false),
            away(code, &preview.fingerprint),
        )
        .await;

    assert!(preview.contents.contains(TITLE), "{}", preview.contents);
    assert!(
        preview.contents.contains(&format!("#{id}")) && preview.contents.contains("local"),
        "どこへ打つかが、人の読む文に無い: {}",
        preview.contents
    );
    assert!(preview.contents.contains("Enter は押しません"));
    assert!(!preview.contents.contains(FAKE_PASSWORD));
    for refused in [changed, missing] {
        let said = refused.expect_err("指紋が合わないのに打った").to_string();
        assert!(said.contains("指紋"), "{said}");
    }
    assert_eq!(revealed_so_far, 0, "通していないのにパスワードを開いた");
    assert!(as_read.is_ok(), "読んだとおりの頼みが通らない: {as_read:?}");
}

#[tokio::test]
async fn from_away_a_console_that_is_not_asking_for_a_password_is_refused() {
    // 出先の人には端末が見えない。**シェルの入力待ちへは、打たない。**
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    paired(&desk.engine).await;
    let id = ai_console(&desk.engine).await;
    until_tail_has(&desk.engine, id, "$").await;
    let before = desk.engine.console_tail_of(id).await.unwrap_or_default();

    let preview = desk
        .engine
        .away_login_preview(TITLE, console_target(id, true))
        .await;
    let used = desk
        .engine
        .use_saved_login(
            TITLE,
            console_target(id, true),
            away(password_key().code_at(NOW), "AAAA"),
        )
        .await;

    for refused in [preview.map(|_| ()), used.map(|_| ())] {
        let said = refused.expect_err("聞かれていない所へ打てる").to_string();
        assert!(
            said.contains("パスワードを聞いている形ではありません"),
            "{said}"
        );
    }
    assert_eq!(desk.logins.revealed(), 0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        before,
        desk.engine.console_tail_of(id).await.unwrap_or_default(),
        "何かが端末へ打たれた"
    );
}

#[tokio::test]
async fn a_refused_request_cannot_be_put_up_again_and_three_refusals_pause_the_door() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&["a", "b", "c", "d"]), "").await;
    let id = ai_console(&desk.engine).await;

    // 断られた頼みを、すぐ出し直す。
    asked_and_declined(&desk, "a", id).await;
    let again = desk
        .engine
        .use_saved_login("a", console_target(id, false), on_screen(5))
        .await;
    let asked_again = desk.engine.login_use_request().is_some();
    // 題を変えて、続けて断られる。
    asked_and_declined(&desk, "b", id).await;
    asked_and_declined(&desk, "c", id).await;
    let paused = desk
        .engine
        .use_saved_login("d", console_target(id, false), on_screen(5))
        .await;
    let asked_while_paused = desk.engine.login_use_request().is_some();
    // 人が画面で操作する（端末に打とうとする。AI が握っているので断られるが、人は居る）。
    let _ = desk.engine.console_type_into(Actor::Human, id, b"x").await;
    let waiting = using_title(&desk.engine, "d", console_target(id, false), on_screen(10));
    let asked_after = until_asked(&desk.engine).await;
    answer_current(&desk.engine, false)
        .await
        .expect("人が答えられない");
    let _ = waiting.await;

    let said = again
        .expect_err("断られた頼みを、すぐ出し直せた")
        .to_string();
    assert!(said.contains("さっき人に断られました"), "{said}");
    assert!(!asked_again, "断られた頼みの問いが、また画面に出た");
    let said = paused.expect_err("3 回断られても止まらない").to_string();
    assert!(said.contains("この口を止めています"), "{said}");
    assert!(!asked_while_paused, "止めているのに、問いが画面に出た");
    assert_eq!(asked_after.title, "d", "人が操作しても、口が解けない");
    assert_eq!(desk.logins.revealed(), 0);
}

#[tokio::test]
async fn stopping_the_ai_takes_the_question_down_and_forgets_what_it_was_masking() {
    needs_server!();
    let desk = desk(FakeLogins::unlocked(&[TITLE]), "").await;
    let id = ai_console(&desk.engine).await;
    desk.engine
        .console_type_into(Actor::Ai, id, b"exec cat\r")
        .await
        .expect("打てない");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let waiting = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    answer_current(&desk.engine, true)
        .await
        .expect("人が答えられない");
    waiting.await.expect("落ちた").expect("打てなかった");
    until_tail_has(&desk.engine, id, MASK).await;
    let stream = desk
        .engine
        .console_stream(id)
        .await
        .expect("端末の出力が無い");

    // 問いが出ているあいだに、人が［AI を止める］。
    let asking = using(&desk.engine, console_target(id, true), on_screen(10));
    until_asked(&desk.engine).await;
    desk.engine.revoke_all_standing(Actor::Human).await;
    let stopped = asking.await.expect("落ちた");

    assert!(
        matches!(stopped, Err(EngineError::SavedLoginDeclined)),
        "止めたのに、問いが断られていない: {stopped:?}"
    );
    assert!(
        desk.engine.login_use_request().is_none(),
        "問いが残っている"
    );
    // **伏せるために覚えた字は、もう持っていない**（同じ字を流しても、置き換えない）。
    stream
        .push(format!("{FAKE_PASSWORD}\r\n").as_bytes())
        .expect("流せない");
    assert!(
        stream.plain_tail().ends_with(&format!("{FAKE_PASSWORD}\n")),
        "止めたあとも、伏せる字を覚えている"
    );
    // すでに伏せた分は、伏せたまま。
    assert!(stream.plain_tail().contains(MASK));
}
