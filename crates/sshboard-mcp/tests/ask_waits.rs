//! **頼む口は、人が押すまでその場で待つ**（2026-12-02・オーナーの指摘）。
//!
//! > 「許可してください」と言ったきり、ぼーっと止まる。
//! > 勝手に気づいて進んでくれないとタイムロス。
//!
//! 待つ中身は engine 側で確かめています（`sshboard-engine/tests/ask_and_wait.rs`）。
//! ここで見るのは、**MCP の頼む口がその待つ道を通ること**と、
//! **説明文が「許可されたら呼び直して」と AI に言わなくなったこと**です ——
//! 説明が古いままだと、AI は待ち終わった呼びをもう一度投げ、人にもう一度尋ねます。

use std::fs;
use std::path::Path;

fn source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ssh_tools.rs");
    fs::read_to_string(&path).expect("ssh_tools.rs を読めません")
}

/// 道具 1 本の本体を切り出す（4 字下げの `}` で終わる）。
fn body_of(text: &str, name: &str) -> String {
    let at = text
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("{name} が見つかりません"));
    let end = text[at..]
        .find("\n    }\n")
        .map(|found| at + found)
        .unwrap_or(text.len());
    text[at..end].to_owned()
}

/// 道具 1 本の説明文（`#[tool(` から本体の手前まで）。
fn description_of(text: &str, name: &str) -> String {
    let at = text
        .find(&format!("pub async fn {name}("))
        .unwrap_or_else(|| panic!("{name} が見つかりません"));
    let start = text[..at].rfind("#[tool(").expect("説明が見つかりません");
    text[start..at].to_owned()
}

#[test]
fn run_operation_waits_for_the_person_in_the_same_call() {
    let body = body_of(&source(), "run_operation");
    assert!(body.contains("run_operation_asking("), "{body}");
}

#[test]
fn console_open_waits_for_the_person_in_the_same_call() {
    let body = body_of(&source(), "console_open");
    assert!(body.contains("console_asking("), "{body}");
}

#[test]
fn the_descriptions_no_longer_tell_the_ai_to_call_again_after_approval() {
    let text = source();
    for name in ["run_operation", "console_open"] {
        let said = description_of(&text, name);
        assert!(
            !said.contains("call it again once they have allowed it"),
            "{name} の説明が、まだ「許可されたら呼び直して」と言っている"
        );
        assert!(
            said.contains("waits"),
            "{name} の説明が、その場で待つことを言っていない"
        );
    }
}

/// **出先の許可**（2026-12-04）: 6 桁を渡す口は、時刻を自分で決めず、
/// engine の `approve_with_code` を通ること。説明文は「人に 6 桁をもらう」と言うこと
/// —— **エージェントが数字を作ろうとしない**ように。
#[test]
fn approve_with_code_asks_the_person_for_the_digits_and_goes_through_the_engine() {
    let text = source();
    let body = body_of(&text, "approve_with_code");
    assert!(body.contains(".approve_with_code("), "{body}");
    let said = description_of(&text, "approve_with_code");
    assert!(
        said.contains("authenticator"),
        "認証アプリの 6 桁だと言っていない: {said}"
    );
    assert!(
        said.contains("remote = true"),
        "出先から許可できる操作の条件を言っていない: {said}"
    );
}

/// **出先から提案を登録する**（2026-12-06）: 全文と指紋は、エージェントの文章ではなく
/// **ツールの結果**に載せる（RC の画面にそのまま出て、エージェントが書き換えられない）。
/// 指紋が渡されたら、engine の `register_with_code` を通ること。
#[test]
fn the_full_draft_and_its_fingerprint_reach_the_person_through_tool_results() {
    let text = source();
    for name in ["propose_operation", "pending_status"] {
        let body = body_of(&text, name);
        assert!(
            body.contains(".proposal_for_remote("),
            "{name} の結果に、出先で読む全文と指紋が載っていない"
        );
    }
    let body = body_of(&text, "approve_with_code");
    assert!(body.contains(".register_with_code("), "{body}");
    let said = description_of(&text, "approve_with_code");
    assert!(
        said.contains("fingerprint"),
        "指紋を人にもらうと言っていない: {said}"
    );
}

/// **6 桁は用途ごとに別**: 実行用と登録用は、人の認証アプリの別の項目。
/// 説明文は、**どちらの用途の数字を頼むのかを人に正しく伝える**ことと、
/// **片方だと言ってもう片方を頼まない**ことを、エージェントに言うこと。
#[test]
fn approve_with_code_tells_the_agent_the_two_codes_are_different_entries() {
    let text = source();
    let said = description_of(&text, "approve_with_code");
    for word in ["sshboard-register", "purpose", "different entries"] {
        assert!(said.contains(word), "{word} が説明に無い: {said}");
    }
    assert!(
        said.contains("Never describe one as the other"),
        "用途を偽って頼むなと言っていない: {said}"
    );
    assert!(
        !said.contains("cannot compute it"),
        "指紋が守りであるかのような説明が残っている: {said}"
    );
    let body = body_of(&text, "approve_with_code");
    assert!(
        body.contains("purpose_of("),
        "用途を引数から決めていない: {body}"
    );
}

/// **席の呼びの上限より先に返す**（2026-12-07・別の席からの報告）。
/// 5 分待っていた間に、席の側が先に時間切れになり、問いだけが残りました。
#[test]
fn asking_returns_before_a_typical_client_timeout() {
    let text = source();
    let line = text
        .lines()
        .find(|line| line.contains("const ASK_WAIT"))
        .expect("ASK_WAIT が無い");
    let secs: u64 = line
        .split("from_secs(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|n| n.trim().parse().ok())
        .expect("秒数が読めない");
    assert!(
        secs <= 55,
        "待つ長さが {secs} 秒。席の上限（60 秒の所が多い）を超える"
    );
}

/// **許可されたのか断られたのかを、pending_status で読める**（2026-12-07）。
#[test]
fn pending_status_says_whether_the_last_question_was_approved_or_refused() {
    let body = body_of(&source(), "pending_status");
    assert!(body.contains(".last_operation_answer("), "{body}");
}

/// **いつ・なぜ切れたかを session_status で読める**（2026-12-07・別の席からの報告）。
#[test]
fn session_status_says_when_and_why_each_connection_closed() {
    let body = body_of(&source(), "session_status");
    assert!(body.contains(".closed_connections("), "{body}");
}
