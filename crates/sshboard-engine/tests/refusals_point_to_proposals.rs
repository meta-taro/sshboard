//! **一覧に無くて断るとき、その場で人に頼める口を言う**（2026-12-07・別の席からの報告）。
//!
//! 読みたいコマンドが一覧に無く、席は何も読めずに接続を閉じました。
//! 人に頼む口（`propose_operation`）は在ったのに、**断りの文がそれを言わなかった**ので、
//! 席は気づけず、人に口頭で伝えるしかありませんでした。

use sshboard_engine::EngineError;

#[test]
fn a_readonly_refusal_names_the_tool_that_asks_the_person() {
    let said = EngineError::NotAllowed {
        id: "plugin-log".into(),
    }
    .to_string();
    assert!(said.contains("propose_operation"), "{said}");
}

#[test]
fn an_operation_refusal_names_the_tool_that_asks_the_person() {
    for empty in [true, false] {
        let said = EngineError::OperationNotAllowed {
            id: "restart".into(),
            path: "/x/operations.toml".into(),
            empty,
        }
        .to_string();
        assert!(said.contains("propose_operation"), "{said}");
    }
}
