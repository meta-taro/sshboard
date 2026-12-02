//! **長く待つ呼びの最中に、会期が消えないこと**（2026-12-02・実運用の報告）。
//!
//! 0.1.60 で、頼む口（`run_operation`）は人が［許可］を押すまで最長 5 分その場で
//! 待つようにしました。実運用では ——
//!
//! > 5 分で「尋ねています」で返るはずのところが、返ってこなかった。
//! > Claude Code の側で 1800 秒の上限に当たって打ち切られた。
//!
//! 原因は rmcp の会期の**「300 秒なにも来なければ畳む」**でした。
//! 呼びが 1 本走っている最中でも、行き来が無ければ「何も無い」と数えます。
//! **待つ長さ（300 秒）と畳む長さ（300 秒）が同じ**なので、
//! 返事ができた頃には会期が無く、**返事はどこにも届きません。**
//!
//! ここでは**外のクライアントと同じ経路**（生の JSON-RPC を HTTP）で投げ、
//! 時計を進めて、**5 分待った呼びの返事が届くこと**を見ます。
//!
//! **実時間で 5 分ほどかかります**（時計を止めても、本物の HTTP を挟むと進みが遅い）。
//! 縮めるために待つ長さを差し替える口は作りません —— 差し替えると、
//! **本物の 300 秒と本物の会期の上限**の組み合わせを見たことにならないからです。

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::Band;
use sshboard_connections::ConnectionsWatch;
use sshboard_engine::Engine;
use sshboard_mcp::{serve, ServeParts};
use sshboard_stream::OutputStream;

const TOKEN: &str = "long-calls-keep-their-session-token";
const INIT_BODY: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"sshboard-test","version":"0"}}}"#;
const INITIALIZED_BODY: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
/// **誰も［許可］を押さない**呼び。最長まで待ってから返るはず。
const RUN_BODY: &str = r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_operation","arguments":{"connection_id":"vm","operation_id":"reload-httpd"}}}"#;

/// 接続一覧と操作の一覧を 1 本だけ置いた Engine。**1 件も繋いでいません。**
fn engine_with_operation(dir: &tempfile::TempDir) -> Arc<Engine> {
    let path = dir.path().join("connections.toml");
    std::fs::write(
        &path,
        "version = 1\n\n[[connections]]\nid = \"vm\"\nname = \"vm\"\n\
         host = \"127.0.0.1\"\nport = 65000\nuser = \"nobody\"\n",
    )
    .expect("接続一覧を書けない");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"reload-httpd\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"設定を読み直させる（無停止）\"\nmax_per_hour = 5\n",
    )
    .expect("操作の一覧を書けない");
    Arc::new(Engine::new(
        Band::new(),
        Arc::new(OutputStream::new()),
        path,
    ))
}

fn payload(body: &str) -> Option<serde_json::Value> {
    body.lines()
        .map(|line| line.strip_prefix("data:").unwrap_or(line).trim())
        .filter(|raw| raw.starts_with('{'))
        .find_map(|raw| serde_json::from_str(raw).ok())
}

async fn post(
    client: &reqwest::Client,
    url: &str,
    session: Option<&str>,
    body: &'static str,
) -> reqwest::Response {
    let mut request = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .body(body);
    if let Some(id) = session {
        request = request.header("Mcp-Session-Id", id);
    }
    request.send().await.expect("MCP へ届かない")
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_run_operation_still_gets_its_reply_after_five_minutes() {
    // Arrange
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let endpoint = serve(ServeParts {
        band: Band::new(),
        stream: Arc::new(OutputStream::new()),
        connections_watch: Arc::new(ConnectionsWatch::new()),
        engine: Some(engine_with_operation(&dir)),
        view: None,
        capture: None,
        token: Some(TOKEN.to_string()),
        port: 0,
        ack_timeout: Duration::from_secs(5),
    })
    .await
    .expect("MCP が立ち上がらない");
    let url = endpoint.url();
    let client = reqwest::Client::new();
    let hello = post(&client, &url, None, INIT_BODY).await;
    let session = hello
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .expect("会期の番号が来ない");
    let _ = hello.text().await;
    let ready = post(&client, &url, Some(&session), INITIALIZED_BODY).await;
    let _ = ready.text().await;

    // Act — 人は押さない。時計は勝手に進みます（start_paused）。
    let answered = tokio::time::timeout(Duration::from_secs(400), async {
        let reply = post(&client, &url, Some(&session), RUN_BODY).await;
        let status = reply.status();
        (status, reply.text().await.unwrap_or_default())
    })
    .await;

    // Assert — **返事が来ること。**来なければ、AI は 1800 秒の上限まで黙って待ちます。
    let (status, body) = answered.expect("**400 秒たっても返事が来ない**（会期が畳まれている）");
    assert!(status.is_success(), "返事が失敗で来た: {status} {body}");
    let reply = payload(&body).unwrap_or_else(|| panic!("JSON-RPC の返事が無い: {body}"));
    assert_eq!(reply["id"], 5, "別の返事が来た: {reply}");
    assert!(
        body.contains("asking") || body.contains("尋ね"),
        "「尋ねています」で返っていない: {body}"
    );
}
