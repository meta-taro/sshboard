//! **許可されたのか、断られたのかを、あとから読める**（2026-12-07・別の席からの報告）。
//!
//! 席の呼びが先に時間切れになったあと、`pending_status` の `waitingForOperation` は
//! `null` になるだけで、**許可されたのか断られたのか区別が付かず**、
//! 呼び直してよいかを判断できませんでした。

use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_engine::{Engine, EngineError, OperationAnswer};
use sshboard_stream::OutputStream;

fn engine(dir: &tempfile::TempDir) -> Arc<Engine> {
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        "version = 1\n\n[[connections]]\nid = \"vm\"\nname = \"vm\"\n\
         host = \"127.0.0.1\"\nport = 65000\nuser = \"nobody\"\n",
    )
    .expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"dry\"\nrun = \"echo dry\"\n\
         description = \"試すだけ\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    Arc::new(Engine::new(
        Band::new(),
        Arc::new(OutputStream::new()),
        path,
    ))
}

async fn asked(engine: &Engine) {
    let first = engine.run_operation_with(Actor::Ai, "dry", None).await;
    assert!(
        matches!(first, Err(EngineError::OperationApprovalNeeded { .. })),
        "問いが出ていない: {first:?}"
    );
}

#[tokio::test]
async fn nothing_is_reported_before_anyone_answered() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    asked(&engine).await;
    assert!(engine.last_operation_answer().await.is_none());
}

#[tokio::test]
async fn an_approval_that_has_not_run_yet_says_so() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    asked(&engine).await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("答えられない");

    let got = engine
        .last_operation_answer()
        .await
        .expect("答えが読めない");
    // 繋いでいない試験なので、接続は問いに載ったものをそのまま返すことだけを見ます。
    let OperationAnswer {
        operation_id,
        approved,
        waiting_to_run,
        ..
    } = got;
    assert_eq!(operation_id, "dry");
    assert!(approved, "許可したのに断ったと読める");
    assert!(waiting_to_run, "許可済み・まだ走っていない、が読めない");
}

#[tokio::test]
async fn a_refusal_is_reported_as_a_refusal() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    asked(&engine).await;
    engine
        .answer_operation(Actor::Human, false, None)
        .await
        .expect("答えられない");

    let got = engine
        .last_operation_answer()
        .await
        .expect("答えが読めない");
    assert!(!got.approved, "断ったのに許可と読める");
    assert!(!got.waiting_to_run);
}

#[tokio::test]
async fn asking_again_forgets_the_old_answer() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    asked(&engine).await;
    engine
        .answer_operation(Actor::Human, false, None)
        .await
        .expect("答えられない");
    asked(&engine).await;
    assert!(
        engine.last_operation_answer().await.is_none(),
        "新しい問いに、前の答えが付いている"
    );
}

/// **問いがまだ出ていなくても、出て答えられるまで待つ**（2026-12-07・別の席からの報告）。
///
/// 前は、問いが出る前に `await_answer` を呼ぶと、すぐ `nothingPending` で返り、
/// 席は時間を区切って何度も呼び直していました（初めての接続のホスト鍵など）。
#[tokio::test]
async fn waiting_before_the_question_appears_still_catches_the_answer() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    let waiting = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move {
            engine
                .wait_for_answer(std::time::Duration::from_secs(5))
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    asked(&engine).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("答えられない");

    let got = waiting.await.expect("待ちが落ちた");
    assert!(
        matches!(got, sshboard_engine::Answered::Answered { .. }),
        "問いが後から出たら、答えを拾えない: {got:?}"
    );
}
