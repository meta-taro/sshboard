//! **保存したパスワードを AI が使う口の、断り方。サーバーを一切使いません。**
//!
//! 打つ所まで行く道（人が画面で押す・出先の 6 桁・伏せ字）は端末が要るので、
//! 実機のテストにあります（`saved_login_live.rs`）。ここで見張るのは、
//! **打つ先が無いときに、問いも出さず、パスワードも開かずに断ること**です。
//!
//! 1. 題の一覧は題だけで、入れ物が閉じていても読める
//! 2. 入れ物が繋がれていなければ、使えないと言う
//! 3. 無い題・重なった題では、問いを出さない
//! 4. AI の握る端末が無ければ（人が握っている・開いていない）、問いを出さない
//! 5. パスワード待ちの操作の問いが無ければ、問いを出さない
//! 6. 人の答えを、AI は代わりに出せない
//! 7. ほかの用途の種で通る 6 桁は、パスワード用としては通らない（逆も）

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_engine::{
    Engine, EngineError, LoginApproval, LoginTarget, RemotePurpose, SavedLogins,
};
use sshboard_stream::OutputStream;

mod common;
use common::logins::{FakeLogins, FAKE_PASSWORD};

const ON: &str = "test-a";
const NOW: u64 = 1_234_567_890;

fn engine_in(dir: &tempfile::TempDir) -> Engine {
    let path = dir.path().join("connections.toml");
    std::fs::write(&path, "version = 1\n").expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n\
         [[operation]]\nid = \"photo-dry\"\nrun = \"php photo.php --dry\"\n\
         description = \"写真の写しを試すだけ\"\nmax_per_hour = 5\nremote = true\n",
    )
    .expect("操作の一覧を書けない");
    Engine::new(Band::new(), Arc::new(OutputStream::new()), path)
}

fn with_logins(engine: &Engine, logins: FakeLogins) -> Arc<FakeLogins> {
    let logins = Arc::new(logins);
    engine.set_saved_logins(Arc::clone(&logins) as Arc<dyn SavedLogins>);
    logins
}

fn on_screen() -> LoginApproval {
    LoginApproval::Screen {
        how_long: Duration::from_millis(200),
    }
}

fn the_console() -> LoginTarget {
    LoginTarget::Console {
        id: None,
        on: Some(ON.to_owned()),
        submit: false,
    }
}

#[tokio::test]
async fn the_list_is_titles_only_and_readable_while_the_vault_is_locked() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    with_logins(&engine, FakeLogins::locked(&["staging db", "wiki"]));

    let titles = engine.saved_login_titles().await.expect("題が読めない");

    assert_eq!(titles, vec!["staging db".to_owned(), "wiki".to_owned()]);
}

#[tokio::test]
async fn without_a_vault_both_doors_say_it_is_not_available() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let listed = engine.saved_login_titles().await;
    let used = engine
        .use_saved_login("wiki", the_console(), on_screen())
        .await;

    for refused in [listed.map(|_| ()), used.map(|_| ())] {
        assert!(
            matches!(refused, Err(EngineError::SavedLoginRefused { .. })),
            "{refused:?}"
        );
    }
}

#[tokio::test]
async fn an_unknown_title_is_refused_before_the_person_is_asked() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let logins = with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let refused = engine
        .use_saved_login("no such entry", the_console(), on_screen())
        .await;

    assert!(
        matches!(refused, Err(EngineError::SavedLoginUnknown { ref title }) if title == "no such entry"),
        "{refused:?}"
    );
    assert!(engine.login_use_request().is_none(), "問いが出ている");
    assert_eq!(logins.revealed(), 0, "断ったのにパスワードを開いた");
}

#[tokio::test]
async fn a_title_held_by_two_entries_is_refused_rather_than_guessed() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    with_logins(&engine, FakeLogins::unlocked(&["wiki", "wiki"]));

    let refused = engine
        .use_saved_login("wiki", the_console(), on_screen())
        .await;

    assert!(
        matches!(
            refused,
            Err(EngineError::SavedLoginAmbiguous { count: 2, .. })
        ),
        "{refused:?}"
    );
    assert!(engine.login_use_request().is_none(), "問いが出ている");
}

#[tokio::test]
async fn with_no_console_open_nothing_is_asked_and_nothing_is_revealed() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let logins = with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let by_name = engine
        .use_saved_login("wiki", the_console(), on_screen())
        .await;
    let by_number = engine
        .use_saved_login(
            "wiki",
            LoginTarget::Console {
                id: Some(7),
                on: None,
                submit: true,
            },
            on_screen(),
        )
        .await;

    for refused in [by_name, by_number] {
        assert!(
            matches!(refused, Err(EngineError::ConsoleNotOpen)),
            "{refused:?}"
        );
    }
    assert!(engine.login_use_request().is_none(), "問いが出ている");
    assert_eq!(logins.revealed(), 0, "断ったのにパスワードを開いた");
}

#[tokio::test]
async fn a_hold_the_person_allowed_but_no_shell_yet_is_not_a_place_to_type() {
    // AI は許可をもらったが、まだ端末を立てていない（握りだけ）。打つ先はありません。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let logins = with_logins(&engine, FakeLogins::unlocked(&["wiki"]));
    let _ = engine.console_take(Actor::Ai, Some(ON)).await;
    engine
        .console_answer(Actor::Human, true)
        .await
        .expect("人が許せない");

    let refused = engine
        .use_saved_login("wiki", the_console(), on_screen())
        .await;

    assert!(
        matches!(refused, Err(EngineError::ConsoleNotOpen)),
        "{refused:?}"
    );
    assert_eq!(logins.revealed(), 0);
}

#[tokio::test]
async fn with_no_password_question_waiting_the_operation_target_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let logins = with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let nothing_asked = engine
        .use_saved_login("wiki", LoginTarget::Operation, on_screen())
        .await;
    // 問いは出ているが、パスワードは求めていない（繋いでいないので、上げ方が無い）。
    let asked = engine.run_operation(Actor::Ai, "photo-dry").await;
    assert!(matches!(
        asked,
        Err(EngineError::OperationApprovalNeeded {
            needs_secret: false,
            ..
        })
    ));
    let no_password_wanted = engine
        .use_saved_login("wiki", LoginTarget::Operation, on_screen())
        .await;

    for refused in [nothing_asked, no_password_wanted] {
        assert!(
            matches!(refused, Err(EngineError::SavedLoginRefused { .. })),
            "{refused:?}"
        );
    }
    assert!(
        engine.operation_request().is_some(),
        "断ったのに、操作の問いを消した"
    );
    assert!(engine.login_use_request().is_none(), "問いが出ている");
    assert_eq!(logins.revealed(), 0);
}

#[tokio::test]
async fn the_ai_cannot_answer_the_question_itself() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let refused = engine.answer_login_use(Actor::Ai, 1, true).await;

    assert!(refused.is_err(), "AI が自分で許可できる");
}

#[tokio::test]
async fn an_answer_with_no_question_on_screen_does_nothing_whichever_way_it_says() {
    // 問いが下りたあとに届いた答え。**閉じているかどうかより先に、番号で断ります**
    // （閉じた入れ物の扱いは、問いが出ている実機のテストで見ています）。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let logins = with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let yes = engine.answer_login_use(Actor::Human, 1, true).await;
    let no = engine.answer_login_use(Actor::Human, 1, false).await;

    for answered in [yes, no] {
        assert!(
            matches!(answered, Err(EngineError::SavedLoginAskChanged)),
            "{answered:?}"
        );
    }
    assert_eq!(logins.revealed(), 0);
}

#[tokio::test]
async fn from_away_nothing_can_be_previewed_without_a_console_the_ai_holds() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    with_logins(&engine, FakeLogins::unlocked(&["wiki"]));

    let no_console = engine.away_login_preview("wiki", the_console()).await;
    let no_title = engine.away_login_preview("none", the_console()).await;

    assert!(
        matches!(no_console, Err(EngineError::ConsoleNotOpen)),
        "{no_console:?}"
    );
    assert!(
        matches!(no_title, Err(EngineError::SavedLoginUnknown { .. })),
        "{no_title:?}"
    );
}

#[tokio::test]
async fn a_password_code_cannot_approve_a_run_or_register_a_proposal() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let run = OneTimeKey::from_bytes(b"12345678901234567890".to_vec());
    let register = OneTimeKey::from_bytes(b"09876543210987654321".to_vec());
    let password = OneTimeKey::from_bytes(b"abcdefghijklmnopqrst".to_vec());
    engine
        .set_remote_key_for(RemotePurpose::Run, Some(run))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Register, Some(register))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Password, Some(password.clone()))
        .await;
    let _ = engine.run_operation(Actor::Ai, "photo-dry").await;
    let code = password.code_at(NOW);

    let approved = engine.approve_with_code(&code, NOW).await;
    let registered = engine.register_with_code(&code, None, NOW).await;

    assert!(
        matches!(approved, Err(EngineError::RemoteApprovalRefused { .. })),
        "パスワード用の 6 桁で、実行を許可できた: {approved:?}"
    );
    assert!(
        registered.is_err(),
        "パスワード用の 6 桁で、登録できた: {registered:?}"
    );
    assert!(
        engine.operation_request().is_some(),
        "通していないのに、問いが消えた"
    );
}

#[tokio::test]
async fn the_refusals_never_carry_the_password() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    with_logins(&engine, FakeLogins::unlocked(&["wiki", "twice", "twice"]));

    let mut said = Vec::new();
    for (title, target) in [
        ("none", the_console()),
        ("twice", the_console()),
        ("wiki", the_console()),
        ("wiki", LoginTarget::Operation),
    ] {
        let refused = engine
            .use_saved_login(title, target, on_screen())
            .await
            .expect_err("通った");
        said.push(format!("{refused} / {refused:?}"));
    }

    for line in said {
        assert!(
            !line.contains(FAKE_PASSWORD),
            "断りにパスワードが出た: {line}"
        );
    }
}
