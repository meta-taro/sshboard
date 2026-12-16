//! **ssh-agent に預けた鍵で、本当に入れるか**（Windows では名前付きパイプ）。
//!
//! これまで Windows の agent の道（`\\.\pipe\openssh-ssh-agent`）は、
//! **人が実機で確かめるまで、一度も通ったことが分からない**所でした。
//! ここでは、試験の中で小さな SSH サーバーを建て、**agent が持っている鍵 1 本だけ**を
//! 受け入れるようにして、製品の `Auth::Agent` で繋ぎます。
//! 通れば、agent へ繋ぎ・鍵を並べ・署名させる道が、その OS で動いたことになります。
//!
//! **agent と鍵は CI が用意します**（`.github/workflows/ci.yml`）。
//! その場で作って捨てる鍵で、秘密ではありません。手元で走らせるときは、
//! `SSHBOARD_TEST_AGENT_PUBKEY` に、agent へ `ssh-add` した鍵の公開鍵ファイルを指してください。
//! **指していなければ、この試験は何もせずに通ります**（agent の無い環境でも走らせるため）。

use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::Duration;

use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::ssh_key::{PrivateKey, PublicKey};
use russh::server;
use sshboard_band::Band;
use sshboard_diag::Diagnostics;
use sshboard_ssh::{Auth, SshError, SshSession, Target, WriteScope};

const PUBKEY_VAR: &str = "SSHBOARD_TEST_AGENT_PUBKEY";

/// 受け入れるのは、この公開鍵だけ。**ほかの鍵で通ったら試験にならない。**
struct OnlyThisKey(PublicKey);

impl server::Handler for OnlyThisKey {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        _user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        if key.public_key.key_data() == self.0.key_data() {
            Ok(server::Auth::Accept)
        } else {
            Ok(server::Auth::reject())
        }
    }
}

/// 試験の間だけのホスト鍵。**毎回違う種から作る**（リポに鍵を置かない）。
fn throwaway_host_key() -> PrivateKey {
    let mut seed = [0u8; 32];
    for chunk in seed.chunks_mut(8) {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u8(0);
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    PrivateKey::new(
        KeypairData::Ed25519(Ed25519Keypair::from_seed(&seed)),
        "sshboard-test-host",
    )
    .expect("ホスト鍵を作れません")
}

/// `accept` を回し続けるサーバーを建て、ポートを返す。
async fn serve(accepted: PublicKey) -> u16 {
    let config = server::Config {
        auth_rejection_time: Duration::from_millis(1),
        auth_rejection_time_initial: Some(Duration::from_millis(1)),
        keys: vec![throwaway_host_key()],
        ..Default::default()
    };
    let config = Arc::new(config);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("待ち受けられません");
    let port = listener.local_addr().expect("ポートが分かりません").port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let handler = OnlyThisKey(accepted.clone());
            let config = config.clone();
            tokio::spawn(async move {
                if let Ok(running) = server::run_stream(config, socket, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    port
}

fn target(port: u16, pinned: Option<String>) -> Target {
    Target {
        id: Some("agent-probe".into()),
        host: "127.0.0.1".into(),
        port,
        user: "probe".into(),
        pinned_fingerprint: pinned,
        known_hosts: String::new(),
        write_scope: WriteScope::Denied,
    }
}

/// 1 回目でホスト鍵の指紋を受け取り、2 回目はそれを登録して `Auth::Agent` で繋ぐ。
async fn connect_with_agent(port: u16) -> Result<SshSession, SshError> {
    let diag = Diagnostics::new();
    let pinned =
        match SshSession::connect(&target(port, None), &Auth::Agent, Band::new(), &diag).await {
            Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
            Err(other) => panic!("初めて見るホストとして断られるはずが: {other}"),
            Ok(_) => panic!("登録していないホストに繋がりました"),
        };
    SshSession::connect(
        &target(port, Some(pinned)),
        &Auth::Agent,
        Band::new(),
        &diag,
    )
    .await
}

fn agent_public_key() -> Option<PublicKey> {
    let path = std::env::var(PUBKEY_VAR).ok()?;
    let text = std::fs::read_to_string(&path).expect("公開鍵ファイルを読めません");
    Some(PublicKey::from_openssh(text.trim()).expect("公開鍵の形が読めません"))
}

#[tokio::test]
async fn the_key_held_by_the_agent_gets_in() {
    let Some(accepted) = agent_public_key() else {
        println!("{PUBKEY_VAR} が無いので、agent の試験は飛ばします");
        return;
    };
    let port = serve(accepted).await;

    let result = tokio::time::timeout(Duration::from_secs(30), connect_with_agent(port))
        .await
        .expect("agent で繋ぐのに 30 秒以上かかりました");

    match result {
        Ok(session) => assert!(!session.is_closed(), "繋がった直後に切れています"),
        Err(error) => panic!("agent に預けた鍵で入れません: {error}"),
    }
}

#[tokio::test]
async fn a_key_the_agent_does_not_hold_is_turned_away() {
    // **通らない側も見る。**どの鍵でも通るサーバーなら、上の試験は何も確かめていない。
    if agent_public_key().is_none() {
        println!("{PUBKEY_VAR} が無いので、agent の試験は飛ばします");
        return;
    }
    let stranger = throwaway_host_key().public_key().clone();
    let port = serve(stranger).await;

    let result = tokio::time::timeout(Duration::from_secs(30), connect_with_agent(port))
        .await
        .expect("断られるまでに 30 秒以上かかりました");

    assert!(
        matches!(result, Err(SshError::Authenticate(_))),
        "agent が持っていない鍵しか受け入れない相手に、認証の失敗以外で返りました: {:?}",
        result.err().map(|e| e.to_string())
    );
}
