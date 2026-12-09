//! **出先から、提案を登録用の 6 桁で登録する**（2026-12-06）。**サーバーを一切使いません。**
//!
//! > **登録に使う 6 桁は、実行の許可とは別の種**になりました（`remote_purposes.rs`）。
//! > 下の指紋は、読んだあとの差し替えに**気づくため**に残していますが、ツールの結果に出て
//! > エージェントにも読めるので、守りには数えません。
//!
//! 0.1.62 の出先の許可で通せたのは「机の前で登録した操作の実行」だけで、
//! 出先では**新しい操作を 1 つも足せず**、仕事が止まりました。
//!
//! 6 桁だけでは「人が答えた」ことしか言えず、「人が中身を読んだ」ことは言えません。
//! そこで sshboard が、提案の全文と**種で鍵をかけた 4 文字の指紋**を
//! ツールの結果に載せます（RC の画面に、エージェントの文章とは別に出るもの）。
//! 人はそれを読み、6 桁と指紋を打ち返します。
//!
//! 見張るのは 6 つ。
//!
//! 1. **6 桁と指紋が合えば登録され、`remote = true` が付く。走りはしない**
//! 2. **指紋が違えば通らない。6 桁も使われない**（読み直して打ち直せる）
//! 3. **中身がすり替われば、前に見せた指紋は通らない**
//! 4. **登録に使った 6 桁は、実行の許可に使えない**（種が別。実行の 6 桁なら通る）
//! 5. **違う 6 桁が 5 回続くと、登録が止まる**（実行の側は `remote_purposes.rs`）
//! 6. 登録していない・提案が無いなら、何も書かない

use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_engine::{Engine, EngineError, OperationProposal, RemotePurpose};
use sshboard_stream::OutputStream;

const NOW: u64 = 1_234_567_890;
const LATER: u64 = NOW + 60;

/// **登録用**の種。実行用（`run_key`）とは別のものです。
fn key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"12345678901234567890".to_vec())
}

/// 実行用の種。
fn run_key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"09876543210987654321".to_vec())
}

/// 登録用の項目を、机の前で認証アプリへ足した状態にする。
async fn paired(engine: &Engine) {
    engine
        .set_remote_key_for(RemotePurpose::Register, Some(key()))
        .await;
}

fn engine(dir: &tempfile::TempDir) -> Arc<Engine> {
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        "version = 1\n\n[[connections]]\nid = \"vm\"\nname = \"vm\"\n\
         host = \"127.0.0.1\"\nport = 65000\nuser = \"nobody\"\n",
    )
    .expect("接続一覧を書けない");
    Arc::new(Engine::new(
        Band::new(),
        Arc::new(OutputStream::new()),
        path,
    ))
}

fn cron(run: &str) -> OperationProposal {
    OperationProposal {
        id: "roster-cron".into(),
        run: run.into(),
        description: "自分の crontab に 1 行足す".into(),
        max_per_hour: 2,
    }
}

async fn proposed(engine: &Engine, proposal: OperationProposal) -> String {
    engine
        .propose_operation(Actor::Ai, proposal)
        .await
        .expect("提案が出ない");
    engine.proposal_fingerprint().await.expect("指紋が出ない")
}

fn registered(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("operations.toml")).unwrap_or_default()
}

fn refused(result: Result<String, EngineError>) -> String {
    match result {
        Err(EngineError::RemoteApprovalRefused { reason }) => reason,
        other => panic!("断られていない: {other:?}"),
    }
}

#[tokio::test]
async fn the_right_digits_and_fingerprint_register_it_for_use_away_but_do_not_run_it() {
    // Arrange
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    paired(&engine).await;
    let shown = proposed(&engine, cron("echo hi")).await;

    // Act
    let done = engine
        .register_with_code(&key().code_at(NOW), Some(&shown), NOW)
        .await;

    // Assert
    assert_eq!(done.expect("登録されない"), "roster-cron");
    let operations = engine.operations().expect("一覧が読めない");
    let added = operations.get("roster-cron").expect("一覧に入っていない");
    assert!(added.remote, "出先で登録したのに remote が付いていない");
    assert_eq!(added.run, "echo hi");
    assert!(engine.operation_proposal().is_none(), "提案が出たまま");
    assert!(
        engine.operation_request().is_none(),
        "登録だけのはずが、実行を問うている"
    );
}

#[tokio::test]
async fn a_wrong_fingerprint_registers_nothing_and_leaves_the_digits_unused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    paired(&engine).await;
    let shown = proposed(&engine, cron("echo hi")).await;
    let wrong = if shown == "AAAA" { "BBBB" } else { "AAAA" };

    let reason = refused(
        engine
            .register_with_code(&key().code_at(NOW), Some(wrong), NOW)
            .await,
    );
    assert!(reason.contains("指紋"), "理由が指紋の話でない: {reason}");
    assert!(!registered(&dir).contains("roster-cron"), "書いてしまった");
    assert!(engine.operation_proposal().is_some(), "提案が消えた");

    // **同じ 6 桁で打ち直せる**（使われていない）。
    let again = engine
        .register_with_code(&key().code_at(NOW), Some(&shown), NOW)
        .await;
    assert_eq!(again.expect("打ち直しが通らない"), "roster-cron");
}

#[tokio::test]
async fn a_fingerprint_for_what_was_read_does_not_pass_once_the_contents_change() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    paired(&engine).await;
    let read = proposed(&engine, cron("echo hi")).await;
    // 人が読んだあとで、同じ id の中身が差し替わった。
    let swapped = proposed(&engine, cron("crontab -r")).await;
    assert_ne!(read, swapped, "中身が違うのに指紋が同じ");

    refused(
        engine
            .register_with_code(&key().code_at(NOW), Some(&read), NOW)
            .await,
    );
    assert!(
        !registered(&dir).contains("crontab -r"),
        "読んでいない中身を書いた"
    );
}

#[tokio::test]
async fn digits_used_to_register_cannot_then_approve_a_run() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    paired(&engine).await;
    engine.set_remote_key(Some(run_key())).await;
    let shown = proposed(&engine, cron("echo hi")).await;
    let code = key().code_at(NOW);
    engine
        .register_with_code(&code, Some(&shown), NOW)
        .await
        .expect("登録されない");

    let ran = engine
        .run_operation_with(Actor::Ai, "roster-cron", None)
        .await;
    assert!(
        matches!(ran, Err(EngineError::OperationApprovalNeeded { .. })),
        "登録しただけで走れる: {ran:?}"
    );
    let reason = match engine.approve_with_code(&code, NOW).await {
        Err(EngineError::RemoteApprovalRefused { reason }) => reason,
        other => panic!("同じ 6 桁で実行まで通った: {other:?}"),
    };
    // **登録の 6 桁は、実行の許可には合わない**（種が別）。
    assert!(reason.contains("合いません"), "{reason}");
    // 新しくなっても、登録の 6 桁では通らない。
    let later = engine.approve_with_code(&key().code_at(LATER), LATER).await;
    assert!(
        later.is_err(),
        "登録の新しい 6 桁で実行まで通った: {later:?}"
    );
    // **実行の 6 桁なら通る。**
    engine
        .approve_with_code(&run_key().code_at(LATER), LATER)
        .await
        .expect("実行の 6 桁で実行の許可が通らない");
}

#[tokio::test]
async fn five_wrong_digits_stop_registering() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    paired(&engine).await;
    let shown = proposed(&engine, cron("echo hi")).await;
    let wrong = if key().code_at(NOW) == "000000" {
        "111111"
    } else {
        "000000"
    };
    for _ in 0..5 {
        refused(engine.register_with_code(wrong, Some(&shown), NOW).await);
    }

    let reason = refused(
        engine
            .register_with_code(&key().code_at(NOW), Some(&shown), NOW)
            .await,
    );
    assert!(reason.contains("止めて"), "5 回で止まっていない: {reason}");
}

#[tokio::test]
async fn nothing_is_written_without_a_registered_phone_or_a_proposal() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    // 提案はあるが、スマホが登録されていない。
    engine
        .propose_operation(Actor::Ai, cron("echo hi"))
        .await
        .expect("提案が出ない");
    assert!(
        engine.proposal_fingerprint().await.is_none(),
        "種が無いのに指紋が出た"
    );
    refused(
        engine
            .register_with_code(&key().code_at(NOW), Some("AAAA"), NOW)
            .await,
    );

    // スマホは登録したが、提案が無い。
    engine.dismiss_proposal();
    paired(&engine).await;
    refused(
        engine
            .register_with_code(&key().code_at(NOW), Some("AAAA"), NOW)
            .await,
    );
    assert!(registered(&dir).is_empty(), "何か書いた");
}
