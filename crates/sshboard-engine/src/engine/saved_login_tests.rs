//! **6 桁の用途の区別**を、サーバー無しで確かめる。
//!
//! 口の全体（題 → 打つ先 → 許可 → 打つ）は端末が要るので、実機のテストにあります
//! （`tests/saved_login_live.rs`）。ここは、その中の「どの種で通すか」だけです。

use std::sync::Arc;

use sshboard_band::Band;
use sshboard_credentials::OneTimeKey;
use sshboard_stream::OutputStream;

use super::*;

const NOW: u64 = 1_234_567_890;

fn key(seed: &[u8; 20]) -> OneTimeKey {
    OneTimeKey::from_bytes(seed.to_vec())
}

fn run_key() -> OneTimeKey {
    key(b"12345678901234567890")
}

fn register_key() -> OneTimeKey {
    key(b"09876543210987654321")
}

fn password_key() -> OneTimeKey {
    key(b"abcdefghijklmnopqrst")
}

async fn engine() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let path = dir.path().join("connections.toml");
    std::fs::write(&path, "version = 1\n").expect("接続一覧を書けない");
    let engine = Engine::new(Band::new(), Arc::new(OutputStream::new()), path);
    engine
        .set_remote_key_for(RemotePurpose::Run, Some(run_key()))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Register, Some(register_key()))
        .await;
    engine
        .set_remote_key_for(RemotePurpose::Password, Some(password_key()))
        .await;
    (dir, engine)
}

fn somewhere() -> Resolved {
    Resolved::Console {
        id: 1,
        connection: "test-a".to_owned(),
        submit: false,
    }
}

#[tokio::test]
async fn a_run_code_and_a_register_code_do_not_pass_for_a_password() {
    let (_dir, engine) = engine().await;

    for other in [run_key(), register_key()] {
        let refused = engine
            .spend_login_code(&other.code_at(NOW), NOW, &somewhere())
            .await;
        assert!(
            matches!(refused, Err(EngineError::SavedLoginAwayRefused { .. })),
            "別の用途の 6 桁で通った: {refused:?}"
        );
    }
}

#[tokio::test]
async fn the_password_code_passes_once_and_never_twice() {
    let (_dir, engine) = engine().await;
    let code = password_key().code_at(NOW);

    engine
        .spend_login_code(&code, NOW, &somewhere())
        .await
        .expect("パスワード用の 6 桁が通らない");
    let again = engine.spend_login_code(&code, NOW, &somewhere()).await;

    assert!(
        matches!(again, Err(EngineError::SavedLoginAwayRefused { .. })),
        "同じ 6 桁が 2 回通った: {again:?}"
    );
}

#[tokio::test]
async fn wrong_tries_for_a_password_do_not_stop_the_run_purpose() {
    let (_dir, engine) = engine().await;

    for _ in 0..5 {
        let _ = engine.spend_login_code("000000", NOW, &somewhere()).await;
    }

    let stopped = engine.login_code_usable().await;
    assert!(
        matches!(stopped, Err(EngineError::SavedLoginAwayRefused { .. })),
        "5 回違っても止まらない"
    );
    assert!(engine.remote_key_registered_for(RemotePurpose::Run).await);
    let mut remote = engine.remote.lock().await;
    assert!(
        super::super::remote::usable_key(remote.of(RemotePurpose::Run), RemotePurpose::Run).is_ok(),
        "パスワード用が止まったら、実行用まで止まった"
    );
}

#[tokio::test]
async fn without_a_password_entry_away_use_is_refused_before_any_code_is_tried() {
    let (_dir, engine) = engine().await;
    engine
        .set_remote_key_for(RemotePurpose::Password, None)
        .await;

    let refused = engine.login_code_usable().await.unwrap_err();

    let said = refused.to_string();
    assert!(
        said.contains("sshboard-password"),
        "項目の名前が無い: {said}"
    );
    assert!(said.contains("画面"), "どこで登録するかが無い: {said}");
}

#[test]
fn the_last_line_shown_to_the_person_is_the_last_non_empty_one() {
    assert_eq!(
        last_line_of("first\n[sudo] password for someone: \n\n").as_deref(),
        Some("[sudo] password for someone: ")
    );
    assert_eq!(last_line_of("\n\n"), None);
    let long = "x".repeat(LAST_LINE_CHARS + 40) + "Password:";
    let shown = last_line_of(&long).expect("行が無い");
    assert_eq!(shown.chars().count(), LAST_LINE_CHARS);
    assert!(shown.ends_with("Password:"), "末尾を落とした");
}
