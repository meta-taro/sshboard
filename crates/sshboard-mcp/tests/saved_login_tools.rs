//! **保存したパスワードを AI が使う口**（`list_saved_logins` / `use_saved_login`）。
//!
//! 打つ中身は engine 側で確かめています（`sshboard-engine/tests/saved_login*.rs`）。
//! ここで見るのは、**MCP の口から出ていくもの**です。
//!
//! 1. 題の一覧は題だけ。入れ物が閉じていても読める。読んだことは帯に残る
//! 2. 断り（無い題・閉じた入れ物・握っていない端末・人が断った・違う用途の 6 桁）は、
//!    理由を言い、パスワードを含まない
//! 3. 通ったときの返事に、パスワードも長さも無い（実機・サーバーが無ければ飛ばします）
//! 4. パスワードを返す道具・渡す引数が、どこにも無い
//!
//! **出てくるパスワードは、見て分かる偽物です。**

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rmcp::handler::server::wrapper::Parameters;
use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_diag::Diagnostics;
use sshboard_engine::{Engine, LoginRefusal, LoginSecret, RemotePurpose, SavedLogins};
use sshboard_mcp::{SshboardMcp, UseSavedLogin};
use sshboard_ssh::{Auth, SshError, SshSession, Target, WriteScope};
use sshboard_stream::OutputStream;
use tokio_util::sync::CancellationToken;

const FAKE_PASSWORD: &str = "not-a-real-password-7";
const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";

struct FakeLogins {
    unlocked: AtomicBool,
}

impl SavedLogins for FakeLogins {
    fn titles(&self) -> Result<Vec<String>, String> {
        Ok(vec!["staging db".to_owned(), "wiki".to_owned()])
    }

    fn is_unlocked(&self) -> bool {
        self.unlocked.load(Ordering::SeqCst)
    }

    fn reveal(&self, _title: &str) -> Result<LoginSecret, LoginRefusal> {
        if self.is_unlocked() {
            Ok(LoginSecret::new(FAKE_PASSWORD.to_owned()))
        } else {
            Err(LoginRefusal::Locked)
        }
    }
}

struct Seat {
    server: SshboardMcp,
    engine: Arc<Engine>,
    band: Band,
    logins: Arc<FakeLogins>,
}

fn seat_at(connections: std::path::PathBuf, unlocked: bool) -> Seat {
    let band = Band::new();
    let stream = Arc::new(OutputStream::new());
    let engine = Arc::new(Engine::new(band.clone(), Arc::clone(&stream), connections));
    let logins = Arc::new(FakeLogins {
        unlocked: AtomicBool::new(unlocked),
    });
    engine.set_saved_logins(Arc::clone(&logins) as Arc<dyn SavedLogins>);
    Seat {
        server: SshboardMcp::new(band.clone(), stream).with_engine(Arc::clone(&engine)),
        engine,
        band,
        logins,
    }
}

fn seat_in(dir: &tempfile::TempDir, unlocked: bool) -> Seat {
    let connections = dir.path().join("connections.toml");
    std::fs::write(&connections, "version = 1\n").expect("接続一覧を書けない");
    seat_at(connections, unlocked)
}

fn asking(title: &str) -> UseSavedLogin {
    UseSavedLogin {
        title: title.to_owned(),
        target: None,
        console_id: None,
        connection_id: Some("test-a".to_owned()),
        submit: None,
        away_code: None,
        away_fingerprint: None,
        away: None,
        timeout_secs: Some(1),
    }
}

async fn refused(seat: &Seat, request: UseSavedLogin) -> String {
    let error = seat
        .server
        .use_saved_login(Parameters(request), CancellationToken::new())
        .await
        .expect_err("通った");
    error.message.to_string()
}

#[tokio::test]
async fn the_list_gives_titles_only_while_locked_and_says_so_on_the_band() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, false);
    let mut seen = seat.band.subscribe();

    let answer = seat.server.list_saved_logins().await.expect("読めない");

    let parsed: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    assert_eq!(parsed["titles"], serde_json::json!(["staging db", "wiki"]));
    let keys: Vec<&String> = parsed.as_object().expect("形").keys().collect();
    assert_eq!(keys.len(), 2, "題のほかの欄が増えている: {keys:?}");
    assert!(!answer.contains(FAKE_PASSWORD));
    let line = tokio::time::timeout(Duration::from_millis(500), seen.recv())
        .await
        .expect("帯に出ない")
        .expect("帯が閉じた");
    assert!(line.line().text().contains("list_saved_logins"));
    assert_eq!(line.line().actor(), Actor::Ai);
}

#[tokio::test]
async fn an_unknown_title_is_refused_with_where_to_look() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, true);

    let said = refused(&seat, asking("no such entry")).await;

    assert!(said.contains("no such entry"), "{said}");
    assert!(said.contains("list_saved_logins"), "{said}");
}

#[tokio::test]
async fn with_no_console_held_by_the_ai_it_is_refused_and_nobody_is_asked() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, true);

    let said = refused(&seat, asking("wiki")).await;

    assert!(said.contains("端末"), "{said}");
    assert!(seat.engine.login_use_request().is_none(), "問いが出ている");
    assert!(!said.contains(FAKE_PASSWORD));
}

#[tokio::test]
async fn the_operation_target_without_a_password_question_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, true);

    let said = refused(
        &seat,
        UseSavedLogin {
            target: Some("operation".to_owned()),
            connection_id: None,
            ..asking("wiki")
        },
    )
    .await;

    assert!(said.contains("run_operation"), "{said}");
}

#[tokio::test]
async fn a_password_code_is_not_taken_by_approve_with_code() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, true);
    let key = OneTimeKey::from_bytes(b"abcdefghijklmnopqrst".to_vec());
    seat.engine
        .set_remote_key_for(RemotePurpose::Password, Some(key))
        .await;
    let request: sshboard_mcp::CodeFromPerson = serde_json::from_value(serde_json::json!({
        "code": "123456",
        "purpose": "password",
    }))
    .expect("引数を作れない");

    let error = seat
        .server
        .approve_with_code(Parameters(request))
        .await
        .expect_err("通った");

    let said = error.message.to_string();
    assert!(said.contains("use_saved_login"), "{said}");
    assert!(said.contains("away_code"), "{said}");
}

#[tokio::test]
async fn pending_status_names_the_title_and_the_target_and_nothing_secret() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let seat = seat_in(&dir, true);

    let status = seat.server.pending_status().await.expect("読めない");

    let parsed: serde_json::Value = serde_json::from_str(&status).expect("JSON");
    assert!(
        parsed
            .as_object()
            .expect("形")
            .contains_key("waitingForSavedLogin"),
        "保存したパスワードの問いの欄が無い: {status}"
    );
    assert!(parsed["waitingForSavedLogin"].is_null());
}

// ---- ここから下は、口の形を文字で確かめる ----

fn source(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{name} を読めません"))
}

fn description_of(text: &str, name: &str) -> String {
    let at = text
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("{name} が見つかりません"));
    let start = text[..at].rfind("#[tool(").expect("説明が見つかりません");
    text[start..at].to_owned()
}

#[test]
fn the_descriptions_say_the_ai_never_sees_the_value_and_the_person_confirms_each_use() {
    let text = source("login_tools.rs");
    let list = description_of(&text, "list_saved_logins");
    let used = description_of(&text, "use_saved_login");

    assert!(list.contains("Titles only"), "{list}");
    for word in [
        "You never see the password",
        "confirms every single use",
        "no standing",
        "sshboard-password",
        "away_code",
        "away_fingerprint",
        "Do not put a declined request up again",
        "********",
    ] {
        assert!(used.contains(word), "{word} が説明に無い: {used}");
    }
}

#[test]
fn the_tool_waits_through_the_engine_and_stops_waiting_when_cancelled() {
    let text = source("login_tools.rs");
    let at = text
        .find("pub async fn use_saved_login(")
        .expect("道具が無い");
    let body = &text[at..];

    assert!(body.contains(".use_saved_login("), "engine を通っていない");
    assert!(body.contains("until_cancelled("), "取り消しを見ていない");
    assert!(
        !body.contains(".expose()"),
        "MCP の口が、開いたパスワードに触っている"
    );
}

#[test]
fn no_tool_returns_or_copies_a_saved_password() {
    // **足した日に気づけるように。**パスワードを返す・写す・見せる口は、AI の側に置きません。
    for file in [
        "login_tools.rs",
        "ssh_tools.rs",
        "server.rs",
        "check_tools.rs",
    ] {
        let text = source(file);
        for banned in [
            "fn reveal_saved_login",
            "fn read_saved_login",
            "fn copy_saved_login",
            "fn get_saved_password",
            "fn show_saved_login",
        ] {
            assert!(!text.contains(banned), "{file} に {banned} がある");
        }
    }
}

#[test]
fn what_the_agent_is_told_up_front_mentions_that_passwords_are_never_shown() {
    let server = source("server.rs");
    let tools = source("ssh_tools.rs");

    assert!(
        server.contains("saved passwords are never shown to you"),
        "繋いだ瞬間の文言に無い"
    );
    assert!(
        tools.contains("WITHOUT reading it"),
        "about_sshboard の「できること」に無い"
    );
}

// ---- 実機（サーバーが無ければ飛ばします） ----

async fn server_is_up() -> bool {
    tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok()
}

async fn fingerprint() -> String {
    let target = Target {
        id: Some("local".into()),
        host: HOST.into(),
        port: PORT,
        user: USER.into(),
        pinned_fingerprint: None,
        known_hosts: String::new(),
        write_scope: WriteScope::default(),
    };
    match SshSession::connect(&target, &Auth::Agent, Band::new(), &Diagnostics::new()).await {
        Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
        Ok(_) => panic!("初見のホストを通している"),
        Err(other) => panic!("繋げません: {other}"),
    }
}

/// 繋いで、AI に端末を握らせた席と、その端末の番号。
async fn live_seat(dir: &tempfile::TempDir, unlocked: bool) -> (Seat, u64) {
    let connections = dir.path().join("connections.toml");
    std::fs::write(
        &connections,
        format!(
            "version = 1\n\n[[connections]]\nid = \"local\"\nname = \"Local test server\"\n\
             host = \"{HOST}\"\nport = {PORT}\nuser = \"{USER}\"\nfingerprint = \"{}\"\n",
            fingerprint().await
        ),
    )
    .expect("接続一覧を書けない");
    let seat = seat_at(connections, unlocked);
    seat.engine
        .connect(Actor::Human, "local", None)
        .await
        .expect("繋がらない");
    let _ = seat.engine.console_open(Actor::Ai, None, 80, 24).await;
    seat.engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");
    seat.engine
        .console_open(Actor::Ai, None, 80, 24)
        .await
        .expect("開けない");
    let id = seat
        .engine
        .console_list()
        .await
        .into_iter()
        .find(|held| held.holder == Actor::Ai)
        .expect("AI の端末が無い")
        .id;
    (seat, id)
}

fn into_console(id: u64) -> UseSavedLogin {
    UseSavedLogin {
        title: "wiki".to_owned(),
        target: Some("console".to_owned()),
        console_id: Some(id),
        connection_id: None,
        submit: Some(false),
        away_code: None,
        away_fingerprint: None,
        away: None,
        timeout_secs: Some(10),
    }
}

/// いま出ている問いに答える（人が、いま見えている窓の釦を押した）。
async fn answer_current(engine: &Engine, allow: bool) -> Result<(), sshboard_engine::EngineError> {
    let ask_id = engine
        .login_use_request()
        .map(|asked| asked.ask_id)
        .expect("答える問いが、画面に出ていない");
    engine.answer_login_use(Actor::Human, ask_id, allow).await
}

/// 端末に、字を返さずに読む入力待ち（「Password: 」）を出させる。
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

async fn until_asked(engine: &Engine) {
    for _ in 0..80 {
        if engine.login_use_request().is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("問いが画面に出ない");
}

#[tokio::test]
async fn approved_the_answer_says_it_was_typed_and_carries_no_value_or_length() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let (seat, id) = live_seat(&dir, true).await;
    let server = seat.server.clone();

    let waiting = tokio::spawn(async move {
        server
            .use_saved_login(Parameters(into_console(id)), CancellationToken::new())
            .await
    });
    until_asked(&seat.engine).await;
    let status = seat.server.pending_status().await.expect("読めない");
    answer_current(&seat.engine, true)
        .await
        .expect("人が答えられない");
    let answer = waiting.await.expect("落ちた").expect("打てなかった");

    let parsed: serde_json::Value = serde_json::from_str(&answer).expect("JSON");
    assert_eq!(parsed["typed"], true);
    assert_eq!(parsed["title"], "wiki");
    assert_eq!(parsed["approvedBy"], "screen");
    assert_eq!(parsed["console"], id);
    assert_eq!(parsed["submitted"], false);
    for seen in [&answer, &status] {
        assert!(!seen.contains(FAKE_PASSWORD), "中身が出た: {seen}");
        assert!(
            !seen.contains(&FAKE_PASSWORD.len().to_string()),
            "長さが出た: {seen}"
        );
    }
    let waiting_for: serde_json::Value = serde_json::from_str(&status).expect("JSON");
    assert_eq!(waiting_for["waitingForSavedLogin"]["title"], "wiki");
    assert_eq!(waiting_for["waitingForSavedLogin"]["console"], id);
}

#[tokio::test]
async fn declined_locked_and_wrong_purpose_code_each_say_why_and_type_nothing() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let (seat, id) = live_seat(&dir, true).await;
    let run = OneTimeKey::from_bytes(b"12345678901234567890".to_vec());
    let password = OneTimeKey::from_bytes(b"abcdefghijklmnopqrst".to_vec());
    seat.engine
        .set_remote_key_for(RemotePurpose::Run, Some(run.clone()))
        .await;
    seat.engine
        .set_remote_key_for(RemotePurpose::Password, Some(password.clone()))
        .await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("時計")
        .as_secs();
    password_prompt(&seat.engine, id).await;
    let before = seat.engine.console_tail_of(id).await.unwrap_or_default();

    // 出先: まず、人が読む文と指紋をもらう（何も打たれない）。6 桁だけでは、同じものが返るだけ。
    let preview = seat
        .server
        .use_saved_login(
            Parameters(UseSavedLogin {
                away: Some(true),
                ..into_console(id)
            }),
            CancellationToken::new(),
        )
        .await
        .expect("読む文が返らない");
    let preview: serde_json::Value = serde_json::from_str(&preview).expect("JSON");
    let fingerprint = preview["fingerprint"].as_str().expect("指紋").to_owned();
    let code_alone = seat
        .server
        .use_saved_login(
            Parameters(UseSavedLogin {
                away_code: Some(password.code_at(now)),
                ..into_console(id)
            }),
            CancellationToken::new(),
        )
        .await
        .expect("読む文が返らない");
    // 実行用の 6 桁を、パスワード用として渡す。
    let wrong_purpose = refused(
        &seat,
        UseSavedLogin {
            away_code: Some(run.code_at(now)),
            away_fingerprint: Some(fingerprint.clone()),
            ..into_console(id)
        },
    )
    .await;
    // 入れ物が閉じている（出先）。
    seat.logins.unlocked.store(false, Ordering::SeqCst);
    let locked = refused(
        &seat,
        UseSavedLogin {
            away_code: Some(password.code_at(now)),
            away_fingerprint: Some(fingerprint),
            ..into_console(id)
        },
    )
    .await;
    seat.logins.unlocked.store(true, Ordering::SeqCst);
    // 人が断る（画面）。
    let server = seat.server.clone();
    let waiting = tokio::spawn(async move {
        server
            .use_saved_login(Parameters(into_console(id)), CancellationToken::new())
            .await
    });
    until_asked(&seat.engine).await;
    answer_current(&seat.engine, false)
        .await
        .expect("人が答えられない");
    let declined = waiting
        .await
        .expect("落ちた")
        .expect_err("断ったのに打った")
        .message
        .to_string();
    // 断られた頼みを、すぐ出し直す。
    let again = refused(&seat, into_console(id)).await;

    assert_eq!(preview["typed"], false);
    assert_eq!(preview["codeFromEntry"], "sshboard-password");
    assert!(
        preview["readThis"]
            .as_str()
            .is_some_and(|text| text.contains("wiki")),
        "人が読む文に、題が無い: {preview}"
    );
    assert!(
        code_alone.contains("\"typed\":false"),
        "6 桁だけで打った: {code_alone}"
    );
    assert!(again.contains("さっき人に断られました"), "{again}");
    assert!(
        seat.engine.login_use_request().is_none(),
        "断られた頼みの問いが、また画面に出た"
    );
    assert!(declined.contains("断られました"), "{declined}");
    assert!(wrong_purpose.contains("パスワード用"), "{wrong_purpose}");
    assert!(locked.contains("閉じています"), "{locked}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = seat.engine.console_tail_of(id).await.unwrap_or_default();
    assert_eq!(before, after, "断ったのに、何かが端末へ打たれた");
    for said in [
        declined,
        wrong_purpose,
        locked,
        again,
        code_alone,
        preview.to_string(),
    ] {
        assert!(!said.contains(FAKE_PASSWORD), "断りに中身が出た: {said}");
    }
}
