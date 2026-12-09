//! **AI に、手元の秘密を持ち出させない。**
//!
//! `upload_file` は手元のパスを 1 つ受け取って、その中身をサーバーへ上げます。
//! AI が名指しするパスを何でも読むと、**sshboard 自身の接続一覧・MCP の合言葉・
//! `~/.ssh` の秘密鍵**をサーバーへ上げて、`read_file` で読み戻せます。
//! AI には接続先も認証情報も渡さない、という約束の抜け道になる。
//!
//! 断るのは **AI だけ**です。人は普通の SFTP クライアントとして、何でも上げられます。
//!
//! **サーバーには繋ぎません。**断るのは繋ぐより手前なので、
//! 「断られた（`Local`）」か「繋いでいないと言われた（`NotConnected`）」かで見分けます。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_engine::{Engine, EngineError};
use sshboard_stream::OutputStream;

const REMOTE: &str = "/srv/app/incoming/file";

/// 設定の置き場（接続一覧の在るディレクトリ）と、その実行体。
fn engine_with_config_dir() -> (tempfile::TempDir, Engine) {
    let config = tempfile::tempdir().expect("一時ディレクトリ");
    let connections = config.path().join("connections.toml");
    std::fs::write(&connections, "version = 1\n").expect("接続一覧を書けない");
    let engine = Engine::new(Band::new(), Arc::new(OutputStream::new()), connections);
    (config, engine)
}

fn placed(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("置けない");
    path
}

async fn ai_uploads(engine: &Engine, local: &Path) -> Result<u64, EngineError> {
    engine.upload_file(Actor::Ai, local, REMOTE).await
}

#[tokio::test]
async fn the_ai_cannot_upload_what_sits_in_the_config_directory() {
    let (config, engine) = engine_with_config_dir();
    let token = placed(config.path(), "mcp-token", b"0123456789abcdef");

    for secret in [config.path().join("connections.toml"), token] {
        let refused = ai_uploads(&engine, &secret).await;
        assert!(
            matches!(refused, Err(EngineError::Local(_))),
            "{} を AI が上げられる: {refused:?}",
            secret.display()
        );
    }
}

#[tokio::test]
async fn the_ai_cannot_upload_something_that_reads_like_a_private_key() {
    // 鍵は `~/.ssh` の外にも置かれる（接続ごとに人が場所を選べる）。**中身でも見る。**
    let (_config, engine) = engine_with_config_dir();
    let elsewhere = tempfile::tempdir().expect("一時ディレクトリ");
    let pem = placed(
        elsewhere.path(),
        "deploy.pem",
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nnot-a-real-key\n-----END OPENSSH PRIVATE KEY-----\n",
    );
    let raw = placed(elsewhere.path(), "raw", b"openssh-key-v1\0not-a-real-key");

    for key in [pem, raw] {
        let refused = ai_uploads(&engine, &key).await;
        assert!(
            matches!(refused, Err(EngineError::Local(_))),
            "{} を AI が上げられる: {refused:?}",
            key.display()
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_into_the_config_directory_is_refused_too() {
    // 綴りを変えただけで通さない。**解いた先で見る。**
    let (config, engine) = engine_with_config_dir();
    let elsewhere = tempfile::tempdir().expect("一時ディレクトリ");
    let link = elsewhere.path().join("innocent.txt");
    std::os::unix::fs::symlink(config.path().join("connections.toml"), &link)
        .expect("リンクを作れない");

    let refused = ai_uploads(&engine, &link).await;

    assert!(
        matches!(refused, Err(EngineError::Local(_))),
        "リンク越しに接続一覧を上げられる: {refused:?}"
    );
}

#[tokio::test]
async fn an_ordinary_file_still_goes_on_to_the_connection() {
    // **断りすぎない。**普通のファイルは囲いまで進む（ここでは繋いでいないので、そこで止まる）。
    let (_config, engine) = engine_with_config_dir();
    let elsewhere = tempfile::tempdir().expect("一時ディレクトリ");
    let release = placed(elsewhere.path(), "release.tar.gz", b"\x1f\x8b not a secret");

    let went_on = ai_uploads(&engine, &release).await;

    assert!(
        matches!(went_on, Err(EngineError::NotConnected)),
        "普通のファイルが手前で止まった: {went_on:?}"
    );
}

#[tokio::test]
async fn a_person_is_not_held_back() {
    // **人（GUI）は制限しない。**自分の鍵を自分のサーバーへ置くのは、人の仕事のうち。
    let (config, engine) = engine_with_config_dir();
    let key = placed(
        config.path(),
        "id_ed25519",
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nnot-a-real-key\n",
    );

    let went_on = engine.upload_file(Actor::Human, &key, REMOTE).await;

    assert!(
        matches!(went_on, Err(EngineError::NotConnected)),
        "人の上げが手前で止まった: {went_on:?}"
    );
}
