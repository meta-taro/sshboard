//! **出先の 6 桁は、用途ごとに別の種**。**サーバーを一切使いません。**
//!
//! 6 桁は「認証アプリを持っている人が、いま答えた」ことしか言えず、
//! **何に答えたのかは言えません。**種が 1 つだと、「X を走らせるので 6 桁をください」と
//! 頼んで受け取った数字を、**別の操作の登録**に使えてしまいます。
//!
//! 6 桁を中身に結び付けることはできないので、**用途に結び付けます。**
//! 人は認証アプリに「実行」と「登録」の 2 つを別々に持ち、どちらの数字を読むかを自分で選びます。
//!
//! 見張るのは 8 つ。
//!
//! 1. **実行の 6 桁では、登録できない**
//! 2. **登録の 6 桁では、実行を許可できない**
//! 3. **登録の種が無ければ、出先からは登録できない**（実行の種があっても）
//! 4. 登録の 6 桁だけで登録できる（指紋は要らない。守りに数えない）
//! 5. **使い回しの禁止は用途ごと**（実行で使った区切りが、登録を塞がない）
//! 6. **違った回数も用途ごと**（登録が止まっても、実行は止まらない）
//! 7. 登録の種を外しても、実行の種は残る
//! 8. **出先で登録した・許可したことは、帯に残る**（人があとで机の前で読める）

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_credentials::OneTimeKey;
use sshboard_engine::{Engine, EngineError, OperationProposal, RemotePurpose};
use sshboard_stream::OutputStream;

const NOW: u64 = 1_234_567_890;

fn run_key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"12345678901234567890".to_vec())
}

fn register_key() -> OneTimeKey {
    OneTimeKey::from_bytes(b"09876543210987654321".to_vec())
}

fn engine_with(dir: &tempfile::TempDir, band: Band) -> Arc<Engine> {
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
         description = \"写真の写しを試すだけ\"\nmax_per_hour = 5\nremote = true\n",
    )
    .expect("操作の一覧を書けない");
    Arc::new(Engine::new(band, Arc::new(OutputStream::new()), path))
}

fn engine(dir: &tempfile::TempDir) -> Arc<Engine> {
    engine_with(dir, Band::new())
}

async fn both_paired(engine: &Engine) {
    engine
        .set_remote_key_for(RemotePurpose::Run, Some(run_key()))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Register, Some(register_key()))
        .await;
}

fn cron() -> OperationProposal {
    OperationProposal {
        id: "roster-cron".into(),
        run: "echo hi".into(),
        description: "自分の crontab に 1 行足す".into(),
        max_per_hour: 2,
    }
}

async fn proposed(engine: &Engine) {
    engine
        .propose_operation(Actor::Ai, cron())
        .await
        .expect("提案が出ない");
}

async fn asked(engine: &Engine) {
    let first = engine
        .run_operation_with(Actor::Ai, "photo-dry", None)
        .await;
    assert!(
        matches!(first, Err(EngineError::OperationApprovalNeeded { .. })),
        "問いが出ていない: {first:?}"
    );
}

fn refused(result: Result<String, EngineError>) -> String {
    match result {
        Err(EngineError::RemoteApprovalRefused { reason }) => reason,
        other => panic!("断られていない: {other:?}"),
    }
}

fn written(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join("operations.toml")).unwrap_or_default()
}

#[tokio::test]
async fn a_run_code_cannot_register_anything() {
    // Arrange
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    proposed(&engine).await;

    // Act: 「走らせるので 6 桁をください」と頼んで受け取った数字を、登録に使う。
    let result = engine
        .register_with_code(&run_key().code_at(NOW), None, NOW)
        .await;

    // Assert
    refused(result);
    assert!(!written(&dir).contains("roster-cron"), "書いてしまった");
    assert!(engine.operation_proposal().is_some(), "提案が消えた");
}

#[tokio::test]
async fn a_run_code_cannot_register_even_with_the_fingerprint_the_agent_can_see() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    proposed(&engine).await;
    // 指紋はツールの結果に出るので、エージェントも読めます。
    let shown = engine.proposal_fingerprint().await.expect("指紋が出ない");

    let result = engine
        .register_with_code(&run_key().code_at(NOW), Some(&shown), NOW)
        .await;

    refused(result);
    assert!(!written(&dir).contains("roster-cron"), "書いてしまった");
}

#[tokio::test]
async fn a_register_code_cannot_approve_a_run() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    asked(&engine).await;

    let result = engine
        .approve_with_code(&register_key().code_at(NOW), NOW)
        .await;

    refused(result);
    assert!(engine.operation_request().is_some(), "問いが下りた");
    let again = engine
        .run_operation_with(Actor::Ai, "photo-dry", None)
        .await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "登録の 6 桁で走れる: {again:?}"
    );
}

#[tokio::test]
async fn without_a_register_entry_nothing_can_be_registered_from_away() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    // **0.1.68 までに登録した人の状態**：実行の種だけがある。
    engine.set_remote_key(Some(run_key())).await;
    proposed(&engine).await;

    let reason = refused(
        engine
            .register_with_code(&run_key().code_at(NOW), None, NOW)
            .await,
    );

    assert!(
        reason.contains("画面"),
        "画面で登録すると言っていない: {reason}"
    );
    assert!(
        reason.contains("登録用"),
        "登録用の項目を足せば出先でもできると言っていない: {reason}"
    );
    assert!(!written(&dir).contains("roster-cron"), "書いてしまった");
    assert!(
        engine.proposal_for_remote().await.is_none(),
        "登録の種が無いのに、出先で登録できるかのように全文を出している"
    );
}

#[tokio::test]
async fn the_register_code_alone_registers_it_but_does_not_run_it() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    proposed(&engine).await;

    let done = engine
        .register_with_code(&register_key().code_at(NOW), None, NOW)
        .await;

    assert_eq!(done.expect("登録されない"), "roster-cron");
    let operations = engine.operations().expect("一覧が読めない");
    assert!(operations.get("roster-cron").expect("入っていない").remote);
    assert!(engine.operation_request().is_none(), "実行を問うている");
}

#[tokio::test]
async fn each_purpose_remembers_its_own_used_codes() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    asked(&engine).await;
    proposed(&engine).await;
    // 実行の 6 桁を、少し先の区切りで使う。
    engine
        .approve_with_code(&run_key().code_at(NOW + 30), NOW + 30)
        .await
        .expect("実行の許可が通らない");

    // **それより前の区切りの登録の 6 桁は、まだ使える**（記録が別）。
    let done = engine
        .register_with_code(&register_key().code_at(NOW), None, NOW)
        .await;
    assert_eq!(done.expect("実行の記録が登録を塞いだ"), "roster-cron");

    // 登録の側では、同じ数字は 2 度通らない。
    proposed_again(&engine).await;
    let reason = refused(
        engine
            .register_with_code(&register_key().code_at(NOW), None, NOW)
            .await,
    );
    assert!(reason.contains("使われ"), "{reason}");
}

async fn proposed_again(engine: &Engine) {
    engine
        .propose_operation(
            Actor::Ai,
            OperationProposal {
                id: "roster-cron-2".into(),
                ..cron()
            },
        )
        .await
        .expect("2 つ目の提案が出ない");
}

#[tokio::test]
async fn wrong_register_codes_stop_registering_but_not_running() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;
    asked(&engine).await;
    proposed(&engine).await;
    let wrong = if register_key().code_at(NOW) == "000000" {
        "111111"
    } else {
        "000000"
    };
    for _ in 0..5 {
        refused(engine.register_with_code(wrong, None, NOW).await);
    }

    let reason = refused(
        engine
            .register_with_code(&register_key().code_at(NOW), None, NOW)
            .await,
    );
    assert!(reason.contains("止めて"), "5 回で止まっていない: {reason}");
    engine
        .approve_with_code(&run_key().code_at(NOW), NOW)
        .await
        .expect("登録が止まったら、実行の許可まで止まった");
}

#[tokio::test]
async fn unpairing_the_register_entry_leaves_running_as_it_was() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine(&dir);
    both_paired(&engine).await;

    engine
        .set_remote_key_for(RemotePurpose::Register, None)
        .await;

    assert!(
        !engine
            .remote_key_registered_for(RemotePurpose::Register)
            .await
    );
    assert!(engine.remote_key_registered_for(RemotePurpose::Run).await);
    assert!(engine.remote_key_registered().await);
    asked(&engine).await;
    engine
        .approve_with_code(&run_key().code_at(NOW), NOW)
        .await
        .expect("登録の種を外したら、実行の許可が通らなくなった");
}

#[tokio::test]
async fn what_was_registered_and_approved_from_away_stays_on_the_band() {
    // **人は出先に居た。**机に戻ったとき、何が足され、何が許可されたかを読めること。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let band = Band::new();
    let mut seen = band.subscribe();
    let engine = engine_with(&dir, band);
    both_paired(&engine).await;

    proposed(&engine).await;
    engine
        .register_with_code(&register_key().code_at(NOW), None, NOW)
        .await
        .expect("登録されない");
    asked(&engine).await;
    engine
        .approve_with_code(&run_key().code_at(NOW), NOW)
        .await
        .expect("許可されない");

    let mut lines = Vec::new();
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_millis(200), seen.recv()).await {
        lines.push(event.line().text().to_owned());
        event.ack();
        if lines.len() > 20 {
            break;
        }
    }
    let registered = lines
        .iter()
        .find(|line| {
            line.contains("roster-cron") && line.contains("出先から") && line.contains("登録")
        })
        .unwrap_or_else(|| panic!("出先で登録したことが帯に無い: {lines:?}"));
    assert!(
        registered.contains("echo hi"),
        "何が登録されたか（走る文字列）が帯に無い: {registered}"
    );
    assert!(
        lines.iter().any(|line| line.contains("photo-dry")
            && line.contains("出先から")
            && line.contains("許可")),
        "出先で許可したことが帯に無い: {lines:?}"
    );
}
