//! **尋ねたら、人が押すまでその場で待つ**（2026-12-02・オーナーの指摘）。**サーバーを一切使いません。**
//!
//! それまでの頼む口は、人に尋ねた瞬間に「尋ねています」で返していました。
//! AI はそこでターンを閉じ、人が［許可］を押しても**気づかずに止まったまま**でした ——
//! 「許可してください」と言って待つだけの AI に、人が毎回声をかけて起こしていました。
//!
//! 見張るのは 5 つ。
//!
//! 1. **押されたら、呼び直さずにそのまま進む**（1 回の呼びで走るところまで行く）
//! 2. **「外すまで許可」でも同じく進む**
//! 3. **断られたら「断られた」と返し、もう一度は尋ねない**（人を疲れさせない）
//! 4. **時間内に答えが無ければ、問いを残したまま「尋ねています」で返す**（黙って固まらない）
//! 5. 端末でも同じ（押されたら握れる・断られたら断られたと言う）

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_engine::{Engine, EngineError};
use sshboard_stream::OutputStream;

const ENOUGH: Duration = Duration::from_secs(5);

/// 接続一覧と、操作の一覧を 1 本だけ置いた Engine。**1 件も繋いでいません。**
fn engine_with_operation(dir: &tempfile::TempDir) -> Arc<Engine> {
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        "version = 1\n\n[[connections]]\nid = \"vm\"\nname = \"vm\"\n\
         host = \"127.0.0.1\"\nport = 65000\nuser = \"nobody\"\n",
    )
    .expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"reload-httpd\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"設定を読み直させる（無停止）\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    Arc::new(Engine::new(
        Band::new(),
        Arc::new(OutputStream::new()),
        path,
    ))
}

/// **人の手**: 問いが画面に出るのを待ってから答える。
async fn person_answers_operation(engine: Arc<Engine>, how: &'static str) {
    let mut asked = engine.subscribe_operation_request();
    while asked.borrow_and_update().is_none() {
        asked.changed().await.expect("問いの口が閉じた");
    }
    match how {
        "allow" => engine.answer_operation(Actor::Human, true, None).await,
        "standing" => engine.answer_operation_standing(Actor::Human, None).await,
        _ => engine.answer_operation(Actor::Human, false, None).await,
    }
    .expect("人が答えられない");
}

async fn person_answers_console(engine: Arc<Engine>, allow: bool) {
    let mut asked = engine.subscribe_console_request();
    while asked.borrow_and_update().is_none() {
        asked.changed().await.expect("問いの口が閉じた");
    }
    engine
        .console_answer(Actor::Human, allow)
        .await
        .expect("人が答えられない");
}

#[tokio::test]
async fn an_operation_allowed_while_waiting_goes_ahead_in_the_same_call() {
    // Arrange
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);
    let person = tokio::spawn(person_answers_operation(Arc::clone(&engine), "allow"));

    // Act
    let ran = engine
        .run_operation_asking(Actor::Ai, "reload-httpd", None, ENOUGH)
        .await;

    // Assert — 許可を使って走りに行った（繋がっていないので、そこで止まるのが正しい）。
    person.await.expect("人の手が落ちた");
    assert!(
        matches!(ran, Err(EngineError::NotConnected)),
        "押されたのに進んでいない: {ran:?}"
    );
    assert!(engine.operation_request().is_none(), "問いが残っている");
}

#[tokio::test]
async fn an_operation_allowed_until_taken_away_also_goes_ahead() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);
    let person = tokio::spawn(person_answers_operation(Arc::clone(&engine), "standing"));

    let ran = engine
        .run_operation_asking(Actor::Ai, "reload-httpd", None, ENOUGH)
        .await;

    person.await.expect("人の手が落ちた");
    assert!(
        matches!(ran, Err(EngineError::NotConnected)),
        "「外すまで許可」で進んでいない: {ran:?}"
    );
}

#[tokio::test]
async fn a_refused_operation_says_refused_and_does_not_ask_again() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);
    let person = tokio::spawn(person_answers_operation(Arc::clone(&engine), "refuse"));

    let ran = engine
        .run_operation_asking(Actor::Ai, "reload-httpd", None, ENOUGH)
        .await;

    person.await.expect("人の手が落ちた");
    assert!(
        matches!(ran, Err(EngineError::OperationRefused { ref id }) if id == "reload-httpd"),
        "断られたと言っていない: {ran:?}"
    );
    assert!(
        engine.operation_request().is_none(),
        "**断られたのに、また尋ねている**"
    );
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_operation_returns_in_time_and_leaves_the_question_up() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);

    let ran = engine
        .run_operation_asking(Actor::Ai, "reload-httpd", None, Duration::from_secs(30))
        .await;

    assert!(
        matches!(ran, Err(EngineError::OperationApprovalNeeded { .. })),
        "時間切れなのに尋ねていると言っていない: {ran:?}"
    );
    assert!(
        engine.operation_request().is_some(),
        "時間切れで問いを消している（人はまだ押せるはず）"
    );
}

#[tokio::test]
async fn the_console_allowed_while_waiting_is_held_in_the_same_call() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);
    let person = tokio::spawn(person_answers_console(Arc::clone(&engine), true));

    let held = engine
        .console_asking(ENOUGH, || engine.console_take(Actor::Ai, Some("vm")))
        .await;

    person.await.expect("人の手が落ちた");
    assert!(held.is_ok(), "押されたのに握れていない: {held:?}");
    assert_eq!(engine.console_holder("vm").await, Some(Actor::Ai));
}

#[tokio::test]
async fn a_refused_console_says_refused_and_does_not_ask_again() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_with_operation(&dir);
    let person = tokio::spawn(person_answers_console(Arc::clone(&engine), false));

    let held = engine
        .console_asking(ENOUGH, || engine.console_take(Actor::Ai, Some("vm")))
        .await;

    person.await.expect("人の手が落ちた");
    assert!(
        matches!(held, Err(EngineError::ConsoleRefused)),
        "断られたと言っていない: {held:?}"
    );
    assert!(
        engine.console_request_on().await.is_none(),
        "**断られたのに、また尋ねている**"
    );
}
