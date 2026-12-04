//! **出先の許可（6 桁）**（2026-12-04・オーナーの決定）。**サーバーを一切使いません。**
//!
//! 人が画面の前に居ないと、許可の問いは誰にも押されず、作業がそこで止まりました。
//! 出先の人は Claude Code のリモート（RC）でエージェントと話しています。
//! **RC の会話はエージェントが全部読めて、自分で打ち返せる**ので、
//! 「許可」や合言葉を会話に出すと、押したのが人だと言えなくなります。
//!
//! そこで、**スマホの認証アプリの 6 桁**を使います。種は机の前で一度だけ登録し、
//! エージェントは持ちません。人が打ち返した 6 桁が合うことが、人が答えた証明です。
//!
//! 見張るのは 7 つ。
//!
//! 1. **合う 6 桁なら、待っている問いが許可され、待っていた呼びがそのまま進む**
//! 2. **人が `remote = true` を書いた操作だけ**（書かなければ画面の前だけ）
//! 3. **1 度使った 6 桁は通らない**（会話に残った数字を使い回させない）
//! 4. **違う 6 桁が 5 回続くと止まる**（総当たりさせない）
//! 5. **登録していなければ通らない**
//! 6. **パスワードが要る操作は、出先からは許可しない**（打つ場所が画面にしか無い）
//! 7. 問いが出ていなければ、何も許可しない（先回りの許可を溜めない）

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_engine::{Engine, EngineError};
use sshboard_stream::OutputStream;

const ENOUGH: Duration = Duration::from_secs(5);
const NOW: u64 = 1_234_567_890;

fn key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"12345678901234567890".to_vec())
}

/// 出先から許可してよい操作 1 本と、よくない操作 1 本。**1 件も繋いでいません。**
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
        "version = 1\n\n\
         [[operation]]\nid = \"photo-dry\"\nrun = \"php photo.php --dry\"\n\
         description = \"写真の写しを試すだけ\"\nmax_per_hour = 5\nremote = true\n\n\
         [[operation]]\nid = \"reload-httpd\"\nrun = \"systemctl reload httpd\"\n\
         description = \"設定を読み直させる\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    Arc::new(Engine::new(
        Band::new(),
        Arc::new(OutputStream::new()),
        path,
    ))
}

/// AI が頼んで、問いが画面に出た状態にする。
async fn asked(engine: &Engine, id: &str) {
    let first = engine.run_operation_with(Actor::Ai, id, None).await;
    assert!(
        matches!(first, Err(EngineError::OperationApprovalNeeded { .. })),
        "問いが出ていない: {first:?}"
    );
}

#[tokio::test]
async fn the_right_six_digits_approve_and_the_waiting_call_goes_ahead() {
    // Arrange
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    engine.set_remote_key(Some(key())).await;
    let waiting = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move {
            engine
                .run_operation_asking(Actor::Ai, "photo-dry", None, ENOUGH)
                .await
        }
    });
    let mut question = engine.subscribe_operation_request();
    while question.borrow_and_update().is_none() {
        question.changed().await.expect("問いの口が閉じた");
    }

    // Act — 人が RC で打ち返した 6 桁を、エージェントが渡す。
    let approved = engine.approve_with_code(&key().code_at(NOW), NOW).await;

    // Assert
    assert_eq!(approved.expect("合う 6 桁なのに通らない"), "photo-dry");
    let ran = waiting.await.expect("待っていた呼びが落ちた");
    assert!(
        matches!(ran, Err(EngineError::NotConnected)),
        "許可されたのに進んでいない: {ran:?}"
    );
    assert!(engine.operation_request().is_none(), "問いが残っている");
}

#[tokio::test]
async fn an_operation_not_marked_remote_cannot_be_approved_from_outside() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    engine.set_remote_key(Some(key())).await;
    asked(&engine, "reload-httpd").await;

    let approved = engine.approve_with_code(&key().code_at(NOW), NOW).await;

    assert!(
        matches!(approved, Err(EngineError::RemoteApprovalRefused { .. })),
        "remote と書かれていないのに通った: {approved:?}"
    );
    assert!(
        engine.operation_request().is_some(),
        "問いを消している（画面の人はまだ押せるはず）"
    );
}

#[tokio::test]
async fn the_same_six_digits_do_not_work_twice() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    engine.set_remote_key(Some(key())).await;
    let code = key().code_at(NOW);
    asked(&engine, "photo-dry").await;
    engine
        .approve_with_code(&code, NOW)
        .await
        .expect("1 回目が通らない");
    // 札を使い切ってから（走りに行き、繋がっていないので止まる）、同じ操作でもう一度問いを立てる。
    let _ = engine
        .run_operation_with(Actor::Ai, "photo-dry", None)
        .await;
    asked(&engine, "photo-dry").await;

    let again = engine.approve_with_code(&code, NOW + 5).await;

    assert!(
        matches!(again, Err(EngineError::RemoteApprovalRefused { ref reason }) if reason.contains("使われ")),
        "**使った 6 桁がもう一度通った**（か、別の理由で断っている）: {again:?}"
    );
}

#[tokio::test]
async fn five_wrong_tries_in_a_row_stop_remote_approval() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    engine.set_remote_key(Some(key())).await;
    asked(&engine, "photo-dry").await;
    let right = key().code_at(NOW);
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };

    for _ in 0..5 {
        assert!(engine.approve_with_code(wrong, NOW).await.is_err());
    }
    let after = engine.approve_with_code(&right, NOW).await;

    assert!(
        matches!(after, Err(EngineError::RemoteApprovalRefused { ref reason }) if reason.contains("止め")),
        "**5 回違ったあとも、合う 6 桁が通った**（総当たりできる）: {after:?}"
    );
    assert!(engine.operation_request().is_some(), "問いを消している");
}

#[tokio::test]
async fn nothing_is_approved_when_no_key_is_registered() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    asked(&engine, "photo-dry").await;

    let approved = engine.approve_with_code(&key().code_at(NOW), NOW).await;

    assert!(
        matches!(approved, Err(EngineError::RemoteApprovalRefused { ref reason }) if reason.contains("登録")),
        "登録していないのに通った: {approved:?}"
    );
}

#[tokio::test]
async fn nothing_is_approved_ahead_of_a_question() {
    // **先回りの許可を溜めない。**問いが出ていないときの 6 桁は、何も許可しません。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    engine.set_remote_key(Some(key())).await;

    let approved = engine.approve_with_code(&key().code_at(NOW), NOW).await;

    assert!(
        matches!(approved, Err(EngineError::RemoteApprovalRefused { .. })),
        "問いが無いのに通った: {approved:?}"
    );
}

#[tokio::test]
async fn the_registered_state_is_reported_without_the_seed() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    assert!(!engine.remote_key_registered().await);

    engine.set_remote_key(Some(key())).await;
    assert!(engine.remote_key_registered().await);

    engine.set_remote_key(None).await;
    assert!(!engine.remote_key_registered().await);
}
