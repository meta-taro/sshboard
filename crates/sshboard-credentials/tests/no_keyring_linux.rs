//! Linux で**鍵束（Secret Service）に届かないとき**の振る舞い。
//!
//! **この製品は、秘密を自分のファイルへ書きません。**届かないなら、失敗で返します。
//! `keyring` の機能の選び方を変えた日に、黙って別の置き場所（プロセスの中だけの偽物や、
//! カーネルの鍵束）へ落ちるようになっても、ここで落ちます。
//!
//! 環境変数を書き換えるので、**この 1 本だけを別の実行体にしています**
//! （ほかのテストと同じプロセスで走らせると、そちらの鍵束への道まで塞ぎます）。
#![cfg(target_os = "linux")]

use sshboard_credentials::{SecretError, SecretStore};

/// どこにも繋がらない D-Bus の宛先。
const NOWHERE: &str = "unix:path=/nonexistent/sshboard-test-no-session-bus";

#[test]
fn 鍵束に届かないときは_置かずに失敗で返す() {
    // Arrange
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", NOWHERE);
    let store = SecretStore::new("sshboard-test-suite-no-keyring");
    let reference = "never-stored";

    // Act
    let put = store.put(reference, "not-a-real-secret");
    let read_back = SecretStore::new("sshboard-test-suite-no-keyring").get(reference);
    let listed = store.names_with_prefix("never-");

    // Assert
    assert!(
        matches!(put, Err(SecretError::Store(_))),
        "鍵束が無いのに、置けたことになっている: {put:?}"
    );
    assert!(
        matches!(read_back, Err(SecretError::Store(_))),
        "鍵束が無いのに、読めたか「無い」と答えた: {read_back:?}"
    );
    assert!(
        matches!(listed, Err(SecretError::Store(_))),
        "鍵束が無いのに、並べられたことになっている: {listed:?}"
    );
}
