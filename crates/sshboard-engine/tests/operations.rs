//! 状態を変える操作の関門（D45 / D47 / Issue #17）。**サーバーを一切使いません。**
//!
//! ここで見たいのは「**走る前に止まるか**」だからです。走ってから止めるのでは、
//! 止めたことになりません。
//!
//! > **「人が見ている」を安全の根拠にしているのを、「人が承認した」に移す**
//!
//! 見張るのは 7 つ。
//!
//! 1. **既定は空。**人が書くまで 1 本も走らない
//! 2. **AI は、人が許可するまで走らせられない**
//! 3. **問いには、実際に打つものが載る**（何を許すのか読めないと答えられない）
//! 4. **AI は自分で自分を許可できない**
//! 5. **断ったら走らない**
//! 6. **許可は使い切り。**1 回の許可で 1 回だけ
//! 7. **人はいつでも走らせられる**（承認も上限もかからない）

use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_engine::OperationProposal;
use sshboard_engine::{Engine, EngineError};
use sshboard_stream::OutputStream;

/// 接続一覧だけ置いた Engine。**1 件も繋いでいません。**
fn engine_in(dir: &tempfile::TempDir) -> Engine {
    let path = dir.path().join("connections.toml");
    std::fs::write(&path, "version = 1\n").expect("接続一覧を書けない");
    Engine::new(Band::new(), Arc::new(OutputStream::new()), path)
}

/// 人が書いた一覧を置く。**製品は既定を 1 本も持ちません。**
fn allow(dir: &tempfile::TempDir) {
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"reload-httpd\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"設定を読み直させる（無停止）\"\nmax_per_hour = 2\n",
    )
    .expect("一覧を書けない");
}

#[tokio::test]
async fn nothing_runs_until_a_person_writes_the_file() {
    // **既定は空**（D3 と同じ立場）。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;

    assert!(
        matches!(refused, Err(EngineError::OperationNotAllowed { .. })),
        "一覧が無いのに通っている: {refused:?}"
    );
}

#[tokio::test]
async fn the_ai_cannot_run_one_until_the_person_allows_it() {
    // **これが芯です。**書いてあるだけでは走りません。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;

    assert!(
        matches!(refused, Err(EngineError::OperationApprovalNeeded { .. })),
        "**承認なしで走ろうとしている**: {refused:?}"
    );
}

#[tokio::test]
async fn the_question_carries_what_would_actually_run() {
    // **何が走るのか読めないと、人は答えられません。**
    // 「restart-httpd を許可しますか」だけでは、実際に何が打たれるか分かりません。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);

    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    let asked = engine.operation_request().expect("問いが立っていない");
    assert_eq!(asked.id, "reload-httpd");
    assert_eq!(asked.runs, "systemctl reload httpd");
    // **繋がっていないので、上げ方も分かりません。**聞かないのが正しい。
    assert!(!asked.needs_secret, "秘密を求めている");
}

#[tokio::test]
async fn a_secret_is_never_carried_in_the_question() {
    // **問いは画面に出ます。**秘密が載ったら、画面と巻き戻しの両方に残ります。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    let asked = engine.operation_request().expect("問いが立っていない");

    // 型として持っていません。**入れる場所がありません。**
    assert_eq!(asked.runs, "systemctl reload httpd");
}

#[tokio::test]
async fn a_secret_the_person_typed_is_spent_with_the_approval() {
    // **1 回の許可で 1 回だけ**（D48）。使ったら消えます。
    // 残ると、**人が見ていない間に何度でも上がれます。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    engine
        .answer_operation(Actor::Human, true, Some("not-a-real-password".into()))
        .await
        .expect("人が許せない");

    // 1 回目は許可を使う（繋がっていないので、そこで止まるのが正しい）。
    let used = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(used, Err(EngineError::NotConnected)),
        "許可が使われていない: {used:?}"
    );

    // 2 回目は、また尋ねる。**秘密も一緒に消えています。**
    let again = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "**秘密が残っている**: {again:?}"
    );
}

#[tokio::test]
async fn refusing_throws_the_secret_away_too() {
    // 断ったのに秘密だけ残る、を作らない。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    engine
        .answer_operation(Actor::Human, false, Some("not-a-real-password".into()))
        .await
        .expect("人が断れない");

    let again = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "断ったのに走ろうとしている: {again:?}"
    );
}

#[tokio::test]
async fn the_ai_cannot_hand_itself_a_secret() {
    // **自分で自分に権限を渡せたら、承認の意味がありません。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    let refused = engine
        .answer_operation(Actor::Ai, true, Some("not-a-real-password".into()))
        .await;

    assert!(refused.is_err(), "AI が自分へ秘密を渡せる: {refused:?}");
    assert!(engine.operation_request().is_some(), "問いが消えている");
}

#[tokio::test]
async fn the_ai_cannot_answer_its_own_request() {
    // **自分で自分を許可できたら、承認の意味がありません。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    let refused = engine.answer_operation(Actor::Ai, true, None).await;

    assert!(refused.is_err(), "AI が自分で許可できてしまう: {refused:?}");
    assert!(engine.operation_request().is_some(), "問いが消えている");
}

#[tokio::test]
async fn refusing_leaves_the_operation_unrunnable() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    engine
        .answer_operation(Actor::Human, false, None)
        .await
        .expect("人が断れない");

    assert!(engine.operation_request().is_none(), "問いが残っている");
    // 断ったのだから、次に呼んでも走らない（また尋ねる）。
    let again = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "断ったのに走ろうとしている: {again:?}"
    );
}

#[tokio::test]
async fn an_approval_is_spent_once() {
    // **使い切り。**1 回許したら 1 回だけ。
    // 許しっぱなしにすると、**人が見ていない間に何度でも走ります。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");

    // 1 回目は許可を使う（繋がっていないので、そこで止まるのが正しい）。
    let used = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(used, Err(EngineError::NotConnected)),
        "許可が使われていない: {used:?}"
    );

    // 2 回目は、また尋ねる。
    let again = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        matches!(again, Err(EngineError::OperationApprovalNeeded { .. })),
        "**1 回の許可で 2 回走ろうとしている**: {again:?}"
    );
}

#[tokio::test]
async fn a_person_never_has_to_ask_anyone() {
    // **人は承認も上限も要りません。**画面の前に居るのだから、見えています。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);

    let ran = engine.run_operation(Actor::Human, "reload-httpd").await;

    // 繋がっていないので、そこで止まるのが正しい。**承認では止まらない。**
    assert!(
        matches!(ran, Err(EngineError::NotConnected)),
        "人が承認を求められている: {ran:?}"
    );
    assert!(engine.operation_request().is_none(), "人に問いが立っている");
}

#[tokio::test]
async fn the_hourly_ceiling_actually_stops_it() {
    // **README にも承認の画面にも「1 時間あたりの上限」があると書いてあります。**
    // `max_per_hour = 0` は書けない、という検証まで入れてあります。
    //
    // **効いていませんでした。**
    //
    // 数えていた入れ物が、**許可の札と同じもの**でした。札は走るときに
    // 取り出されて消えるので、**走った回数は 1 件も残りません。**
    // `lately` は多くても 1 で、`max_per_hour` は 1 以上と決めてあるため、
    // **`lately > max_per_hour` は決して真になりません。**
    //
    // 製品が「止まる所がある」と言っておいて、止まらないのが一番悪い形です。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"once-an-hour\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"1 時間に 1 回だけ\"\nmax_per_hour = 1\n",
    )
    .expect("一覧を書けない");
    let engine = engine_in(&dir);

    // 1 回目。**人が許して、走る**（繋がっていないのでそこで止まるのが正しい）。
    let _ = engine.run_operation(Actor::Ai, "once-an-hour").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let first = engine.run_operation(Actor::Ai, "once-an-hour").await;
    assert!(
        matches!(first, Err(EngineError::NotConnected)),
        "1 回目が走っていない: {first:?}"
    );

    // 2 回目。**人がもう一度許しても、上限で止まる。**
    let _ = engine.run_operation(Actor::Ai, "once-an-hour").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let second = engine.run_operation(Actor::Ai, "once-an-hour").await;

    assert!(
        matches!(second, Err(EngineError::OperationCeiling { .. })),
        "**1 時間あたりの上限が効いていない**: {second:?}"
    );
}

#[tokio::test]
async fn a_person_is_not_stopped_by_the_ceiling() {
    // **上限は AI にかかります。**画面の前に居る人は、見えているので止めません。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"once-an-hour\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"1 時間に 1 回だけ\"\nmax_per_hour = 1\n",
    )
    .expect("一覧を書けない");
    let engine = engine_in(&dir);

    for round in 1..=3 {
        let ran = engine.run_operation(Actor::Human, "once-an-hour").await;
        assert!(
            matches!(ran, Err(EngineError::NotConnected)),
            "{round} 回目で人が止められている: {ran:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_approval_that_is_never_used_does_not_keep_the_secret_forever() {
    // **人が［許可］を押したのに、AI が呼び返してこないことは在ります**
    // （会話が途切れる・別の話に移る）。そのとき**パスワードを抱えた札が
    // 残り続ける**なら、「保存しない」と言っている意味が薄れます。
    //
    // 時計を進めて確かめます（`tokio::time` の時計）。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    engine
        .answer_operation(Actor::Human, true, Some("not-a-real-password".into()))
        .await
        .expect("人が許せない");

    // **6 分後。**押されたことを忘れているべき時間です。
    tokio::time::advance(std::time::Duration::from_secs(6 * 60)).await;

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;

    assert!(
        matches!(refused, Err(EngineError::OperationApprovalNeeded { .. })),
        "**古い許可がそのまま使えている**: {refused:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn an_approval_still_works_a_moment_later() {
    // **短くしすぎない。**AI が呼び返すのは普通は数秒後です。
    // ここが厳しすぎると、**押しても走らない**という別の壊れ方になります。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");

    tokio::time::advance(std::time::Duration::from_secs(30)).await;

    let used = engine.run_operation(Actor::Ai, "reload-httpd").await;

    assert!(
        matches!(used, Err(EngineError::NotConnected)),
        "30 秒で許可が切れている: {used:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn the_ceiling_lets_go_after_an_hour() {
    // **上限は「1 時間あたり」です。**永久に止めるものではありません。
    // 明けないなら、それは上限ではなく禁止です。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(
        dir.path().join("operations.toml"),
        "version = 1\n\n[[operation]]\nid = \"once-an-hour\"\n\
         run = \"systemctl reload httpd\"\n\
         description = \"1 時間に 1 回だけ\"\nmax_per_hour = 1\n",
    )
    .expect("一覧を書けない");
    let engine = engine_in(&dir);

    let _ = engine.run_operation(Actor::Ai, "once-an-hour").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let _ = engine.run_operation(Actor::Ai, "once-an-hour").await;

    // **1 時間と 1 分後。**窓から出ているべき時間です。
    tokio::time::advance(std::time::Duration::from_secs(61 * 60)).await;

    let _ = engine.run_operation(Actor::Ai, "once-an-hour").await;
    engine
        .answer_operation(Actor::Human, true, None)
        .await
        .expect("人が許せない");
    let again = engine.run_operation(Actor::Ai, "once-an-hour").await;

    assert!(
        matches!(again, Err(EngineError::NotConnected)),
        "**1 時間経っても明けていない**: {again:?}"
    );
}

// --- 操作の断り文が、読み取りの許可リストを案内していた（2026-09-27） ----------
//
// `run_operation` は `refuse_readonly` をそのまま呼んでいました。つまり ——
//
// ```
// 知らない操作 id → 「**readonly.toml** に書いてください」
// 実際の書く先   → **operations.toml**
// ```
//
// **正しい所へ書いても直らないほうへ、人を案内していました。**
// 断った記録も `readonly-refused.log` へ落ちていたので、
// **どちらのファイルが足りなかったのかが、記録からも分かりません。**

#[tokio::test]
async fn an_unknown_operation_points_at_operations_toml_not_the_readonly_list() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir); // reload-httpd だけ在る
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "restart-everything").await;
    assert!(matches!(
        refused,
        Err(EngineError::OperationNotAllowed { .. })
    ));

    let said = engine
        .diagnostics()
        .recent(20)
        .into_iter()
        .map(|event| format!("{} {}", event.message, event.hint.unwrap_or_default()))
        .collect::<Vec<_>>();

    assert!(
        said.iter().any(|line| line.contains("operations.toml")),
        "**書く先を案内していない**: {said:?}"
    );
    assert!(
        !said.iter().any(|line| line.contains("readonly.toml")),
        "**違うファイルを案内している**: {said:?}"
    );
    // **在るものを見せる。**打ち間違いなら、これで気づけます。
    assert!(
        said.iter().any(|line| line.contains("reload-httpd")),
        "**在る id を見せていない**: {said:?}"
    );
}

#[tokio::test]
async fn an_empty_operations_file_says_so() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    // **1 行も書かない。**
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(matches!(
        refused,
        Err(EngineError::OperationNotAllowed { .. })
    ));

    let said = engine
        .diagnostics()
        .recent(20)
        .into_iter()
        .map(|event| format!("{} {}", event.message, event.hint.unwrap_or_default()))
        .collect::<Vec<_>>();

    assert!(
        said.iter()
            .any(|line| line.contains("まだ 1 本も書かれていません")),
        "**空であることを言っていない**: {said:?}"
    );
    assert!(
        said.iter().any(|line| line.contains("operations.toml")),
        "**どこへ書けばいいかを言っていない**: {said:?}"
    );
}

/// **断りの文が、正しいファイルを指すこと**（実運用の報告・2026-10-23）。
///
/// 本番で起きたこと ——
///
/// > 人の受け取り方は「sshboard に /etc を書き換える操作が無い」だった。
/// > 「空から始めるのが仕様」という前提は、人には伝わっていなかった。
/// > 結果として、操作は sshboard の画面の外で行われた。
/// > **共有画面に残らず、記録もされない経路に流れた。**
///
/// 原因のひとつがここでした —— 操作を断ったとき、
/// AI が受け取る文は **`readonly.toml`** を指していました。
/// 操作の置き場は **`operations.toml`** です。
/// `NotAllowed` を読み取り専用コマンドと共用していたためです。
///
/// **AI はその間違ったファイル名を人へ伝えます。**
/// 人は書く場所を探して見つけられず、画面の外へ出ました ——
/// `run_command` を作らない決定（D3）が守ろうとしたもの
/// 「**人の見ていない所で終わらせない**」が、まさに裏返った形です。
#[tokio::test]
async fn the_refusal_names_the_file_the_person_must_write() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;
    let said = format!("{}", refused.expect_err("通ってしまった"));

    assert!(
        said.contains("operations.toml"),
        "書く場所を指していない: {said}"
    );
    assert!(
        !said.contains("readonly.toml"),
        "**違うファイルを指している**: {said}"
    );
}

/// **既定が空であることを、断りの文で言うこと。**
///
/// 「無い」と「まだ書いていない」は別です。
/// 前者だと読まれると、人は**製品に機能が無い**と受け取ります
/// （実際にそう受け取られました）。
#[tokio::test]
async fn the_refusal_says_the_list_starts_empty() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let refused = engine.run_operation(Actor::Ai, "reload-httpd").await;
    let said = format!("{}", refused.expect_err("通ってしまった"));

    assert!(
        said.contains("既定") || said.contains("まだ"),
        "「まだ書いていない」と言っていない: {said}"
    );
}

/// **断ったことが帯に出ること。**
///
/// それまで断りは**診断にしか出ていませんでした** —— 人が開かないタブです。
/// 帯は端末の横に常設されたので（UI 案・3 列）、**そこに出れば人は見ます。**
#[tokio::test]
async fn the_refusal_shows_up_in_the_band() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let path = dir.path().join("connections.toml");
    std::fs::write(&path, "version = 1\n").expect("接続一覧を書けない");

    let band = Band::new();
    let mut subscriber = band.subscribe();
    let engine = Engine::new(band, Arc::new(OutputStream::new()), path);

    tokio::spawn(async move { engine.run_operation(Actor::Ai, "reload-httpd").await });

    let event = subscriber.recv().await.expect("帯へ出ていない");
    event.ack();

    assert!(
        event.line().text().contains("reload-httpd"),
        "帯に出ていない: {}",
        event.line().text()
    );
    assert!(
        event.line().text().contains("operations.toml"),
        "**帯でも書く場所を言っていない**: {}",
        event.line().text()
    );
}

// --- AI の提案と、人の登録（実運用の報告・2026-10-23）---------------------
//
// **これは `run_command` ではありません。**
// AI が出すのは提案（ただのデータ）で、**書くのは人**です。
// そして**登録と実行は別の行為**です。

/// **AI の提案が、踏ませない語を含むなら、人に見せる前に断る。**
///
/// 見せてから断ると、人は「押したのに入らない」に当たります。
#[tokio::test]
async fn a_proposal_with_a_forbidden_word_never_reaches_the_person() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let refused = engine
        .propose_operation(
            Actor::Ai,
            sshboard_engine::OperationProposal {
                id: "sneaky".into(),
                run: "sudo cat /root/.ssh/id_ed25519".into(),
                description: "鍵を読む".into(),
                max_per_hour: 1,
            },
        )
        .await;

    assert!(refused.is_err(), "踏ませない語が通っている");
    assert!(
        engine.operation_proposal().is_none(),
        "**人に見せる所まで届いている**"
    );
}

/// **上限の無い提案は入れられない。**止まる所が要ります。
#[tokio::test]
async fn a_proposal_without_a_ceiling_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    let refused = engine
        .propose_operation(
            Actor::Ai,
            sshboard_engine::OperationProposal {
                id: "no-ceiling".into(),
                run: "sudo systemctl reload httpd".into(),
                description: "読み直させる".into(),
                max_per_hour: 0,
            },
        )
        .await;

    assert!(refused.is_err(), "上限 0 が通っている");
}

/// **提案を出しても、まだ走らない。**
///
/// ここが `run_command` との違いです。**提案は実行権ではありません。**
#[tokio::test]
async fn proposing_does_not_make_it_runnable() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);

    engine
        .propose_operation(
            Actor::Ai,
            sshboard_engine::OperationProposal {
                id: "httpd-reload".into(),
                run: "sudo systemctl reload httpd".into(),
                description: "読み直させる".into(),
                max_per_hour: 2,
            },
        )
        .await
        .expect("提案が通らない");

    let refused = engine.run_operation(Actor::Ai, "httpd-reload").await;
    assert!(
        matches!(refused, Err(EngineError::OperationNotAllowed { .. })),
        "**提案しただけで走った**: {refused:?}"
    );
}

/// **人が登録すると、一覧に入る。**書くのは人の側の口です。
#[tokio::test]
async fn the_person_registering_it_puts_it_on_the_list() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let proposal = sshboard_engine::OperationProposal {
        id: "httpd-reload".into(),
        run: "sudo systemctl reload httpd".into(),
        description: "読み直させる".into(),
        max_per_hour: 2,
    };

    engine
        .propose_operation(Actor::Ai, proposal.clone())
        .await
        .expect("提案が通らない");
    engine.register_operation(&proposal).expect("登録できない");

    let listed = engine.operations().expect("読めない");
    assert!(listed.get("httpd-reload").is_some(), "一覧に入っていない");
    // **出した提案は下がる。**出したままだと二度登録されます。
    assert!(engine.operation_proposal().is_none(), "提案が残っている");
}

/// **登録しても、AI はまだ走らせられない。**承認の問いを通ります（D42）。
#[tokio::test]
async fn registering_is_not_the_same_as_allowing_it_to_run() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let proposal = sshboard_engine::OperationProposal {
        id: "httpd-reload".into(),
        run: "sudo systemctl reload httpd".into(),
        description: "読み直させる".into(),
        max_per_hour: 2,
    };
    engine.register_operation(&proposal).expect("登録できない");

    // 繋いでいないので走りませんが、**断られ方が「承認が無い」側**であること。
    let asked = engine.run_operation(Actor::Ai, "httpd-reload").await;
    assert!(
        !matches!(asked, Err(EngineError::OperationNotAllowed { .. })),
        "登録したのに一覧に無い扱い: {asked:?}"
    );
    assert!(
        engine.operation_request().is_some(),
        "**承認の問いが立っていない** —— 登録＝実行になっています"
    );
}

/// **同じ id を 2 つにしない。**どちらが走るのか人が読めません。
#[tokio::test]
async fn registering_the_same_id_twice_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    let proposal = sshboard_engine::OperationProposal {
        id: "httpd-reload".into(),
        run: "sudo systemctl reload httpd".into(),
        description: "読み直させる".into(),
        max_per_hour: 2,
    };
    engine.register_operation(&proposal).expect("1 回目");

    let again = engine.register_operation(&proposal);
    assert!(again.is_err(), "**上書きしている**");
}

/// **断ったら何も書かない。**
#[tokio::test]
async fn dismissing_a_proposal_writes_nothing() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    engine
        .propose_operation(
            Actor::Ai,
            sshboard_engine::OperationProposal {
                id: "httpd-reload".into(),
                run: "sudo systemctl reload httpd".into(),
                description: "読み直させる".into(),
                max_per_hour: 2,
            },
        )
        .await
        .expect("提案が通らない");

    engine.dismiss_proposal();

    assert!(engine.operation_proposal().is_none(), "提案が残っている");
    assert!(
        !dir.path().join("operations.toml").exists(),
        "**断ったのにファイルが出来ている**"
    );
}

// --- 提案が画面へ届くか（実機の報告・2026-10-23）-----------------------------
//
// **5 回呼んだのに、人の画面のどこにも出ない。**帯には 5 行残っている。
// 帯は共有、提案は実行体の中 —— **どこで切れているかを、ここで切り分けます。**

#[tokio::test]
async fn a_proposal_reaches_whoever_is_watching() {
    // **押し出せなければ、提案は無いのと同じ。**
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    let mut watching = engine.subscribe_operation_proposal();

    engine
        .propose_operation(
            Actor::Ai,
            OperationProposal {
                id: "httpd-configtest".into(),
                run: "sudo apachectl configtest".into(),
                description: "書式を確かめる".into(),
                max_per_hour: 20,
            },
        )
        .await
        .expect("提案が通らない");

    watching.changed().await.expect("見張りへ届かない");
    let got = watching.borrow().clone().expect("提案が空");
    assert_eq!(got.id, "httpd-configtest");
}

#[tokio::test]
async fn a_proposal_is_still_there_for_someone_who_looks_later() {
    // **取りこぼし対策。**画面が後から読んでも在ること
    // （起動直後に出された提案が消えない）。
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);

    engine
        .propose_operation(
            Actor::Ai,
            OperationProposal {
                id: "httpd-reload".into(),
                run: "sudo systemctl reload httpd".into(),
                description: "読み直す".into(),
                max_per_hour: 6,
            },
        )
        .await
        .expect("提案が通らない");

    // **誰も見ていない状態で出しても、残っていること。**
    let held = engine.operation_proposal().expect("提案が残っていない");
    assert_eq!(held.id, "httpd-reload");
}

#[tokio::test]
async fn a_proposal_survives_with_nobody_watching_at_all() {
    // **ここが本命。**`watch::Sender::send` は**受け手が 0 本だと失敗します。**
    // 失敗を `let _ =` で捨てていると、**値も入りません。**
    // 画面が後から `operation_proposal()` を読んでも空になります。
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    // 見張りを 1 本も作らずに出す。
    engine
        .propose_operation(
            Actor::Ai,
            OperationProposal {
                id: "nginx-configtest".into(),
                run: "sudo nginx -t".into(),
                description: "書式を確かめる".into(),
                max_per_hour: 20,
            },
        )
        .await
        .expect("提案が通らない");

    assert!(
        engine.operation_proposal().is_some(),
        "**受け手が 0 本のときに提案が消えています。**`send` の失敗を捨てています"
    );
}

// --- 提案を続けて 2 件出すと、先の 1 件が消えていた（実機・2026-10-26）-------------
//
// 提案は 1 枠で、2 件目が 1 件目を**黙って上書き**していました。
// 人の画面からは先の提案が消え、登録もされません。AI からは「出した」ように見えます。
// **黙って消さない。**人が答えるまで、別の提案は断って「待ってから」と言います。

fn proposal(id: &str) -> OperationProposal {
    OperationProposal {
        id: id.into(),
        run: format!("sudo pm2 {id}"),
        description: "試し".into(),
        max_per_hour: 4,
    }
}

#[tokio::test]
async fn a_second_proposal_does_not_silently_replace_the_first() {
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    engine
        .propose_operation(Actor::Ai, proposal("restart"))
        .await
        .expect("1 件目が通らない");

    let second = engine.propose_operation(Actor::Ai, proposal("list")).await;
    assert!(
        matches!(second, Err(EngineError::ProposalPending { ref id }) if id == "restart"),
        "**2 件目が黙って通った**: {second:?}"
    );
    let shown = engine.operation_proposal().expect("提案が消えた");
    assert_eq!(shown.id, "restart", "**先の提案が上書きされた**");
}

#[tokio::test]
async fn proposing_the_same_one_again_updates_it() {
    // 同じ id を出し直すのは、直した版を見せたいとき。断らない。
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    engine
        .propose_operation(Actor::Ai, proposal("restart"))
        .await
        .expect("1 件目");
    let mut fixed = proposal("restart");
    fixed.max_per_hour = 2;
    engine
        .propose_operation(Actor::Ai, fixed)
        .await
        .expect("同じ id の出し直しが断られた");
    assert_eq!(engine.operation_proposal().expect("消えた").max_per_hour, 2);
}

#[tokio::test]
async fn the_next_proposal_goes_through_once_the_person_has_answered() {
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    engine
        .propose_operation(Actor::Ai, proposal("restart"))
        .await
        .expect("1 件目");
    engine.dismiss_proposal();
    engine
        .propose_operation(Actor::Ai, proposal("list"))
        .await
        .expect("答えたあとの 2 件目が通らない");
}

// --- 操作の問いは、操作の言葉で返す（実機・2026-10-26）-----------------------------
//
// run_operation の 1 回目は「端末を使ってよいか、いま人に尋ねています … console_open を
// 1 回呼べば握れます」と返していました。**操作なのに端末の話**で、次の手も違います。
// AI は人の画面に何が出ているか（パスワードの欄があるか・どの接続か）を知らないまま
// 待ち、欄が出ていないことに気づけませんでした。

#[tokio::test]
async fn the_first_call_says_which_operation_where_and_whether_a_password_box_is_shown() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);

    let asked = engine.run_operation(Actor::Ai, "reload-httpd").await;
    match asked {
        Err(EngineError::OperationApprovalNeeded {
            ref id,
            needs_secret,
            ..
        }) => {
            assert_eq!(id, "reload-httpd");
            assert!(
                !needs_secret,
                "繋いでいない（上げ方なし）のにパスワードを聞くと言っている"
            );
        }
        other => panic!("**操作の問いになっていない**: {other:?}"),
    }
    let said = engine
        .run_operation(Actor::Ai, "reload-httpd")
        .await
        .expect_err("許可なしで走った")
        .to_string();
    assert!(
        !said.contains("console_open"),
        "**操作なのに端末の手順を言っている**: {said}"
    );
}

// --- 「今後も許可」（D47 の 4 を改めた・2026-10-26）-----------------------------------
//
// > 操作実行の許可ダイアログに「1 回だけ許可」に加えて「許可を外すまで許可し続ける」がほしい。
// > その恒久許可をあとから確認・解除できる設定の枠がほしい。
//
// オーナーの判断で D47 の「無期限は作らない」を改めた。形は:
// - **操作 id × 接続**ごと。別の接続には付いてこない
// - 切れるのは、人が一覧から外したとき・アプリを終えたとき（保存しない）・［AI を止める］
// - **パスワードの要る操作には付けない**（パスワードは保存しない・D48）
// - 1 時間あたりの上限はそのまま効く

fn is_asking(result: &Result<sshboard_ssh::Ran, EngineError>) -> bool {
    matches!(result, Err(EngineError::OperationApprovalNeeded { .. }))
}

#[tokio::test]
async fn allowing_from_now_on_lets_later_runs_through_without_asking() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);

    assert!(is_asking(
        &engine.run_operation(Actor::Ai, "reload-httpd").await
    ));
    engine
        .answer_operation_standing(Actor::Human, None)
        .await
        .expect("人が今後も許可できない");

    // 1 回目（許した分）も、2 回目も、尋ねずに先へ進む（ここでは繋いでいないので、その先で断られる）。
    assert!(!is_asking(
        &engine.run_operation(Actor::Ai, "reload-httpd").await
    ));
    assert!(
        !is_asking(&engine.run_operation(Actor::Ai, "reload-httpd").await),
        "**今後も許可したのに、また尋ねている**"
    );
}

#[tokio::test]
async fn the_standing_allowances_can_be_listed_and_taken_away() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    engine
        .answer_operation_standing(Actor::Human, None)
        .await
        .expect("許可");

    let listed = engine.standing_allowances().await;
    assert_eq!(listed.len(), 1, "一覧に出ない: {listed:?}");
    assert_eq!(listed[0].operation, "reload-httpd");

    engine
        .revoke_standing(Actor::Human, &listed[0].operation, &listed[0].connection)
        .await;
    assert!(
        engine.standing_allowances().await.is_empty(),
        "外したのに残っている"
    );
    assert!(
        is_asking(&engine.run_operation(Actor::Ai, "reload-httpd").await),
        "**外したのに、尋ねずに走ろうとしている**"
    );
}

#[tokio::test]
async fn stopping_the_ai_takes_every_standing_allowance_away() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    engine
        .answer_operation_standing(Actor::Human, None)
        .await
        .expect("許可");

    engine.revoke_all_standing(Actor::Human).await;
    assert!(engine.standing_allowances().await.is_empty());
    assert!(is_asking(
        &engine.run_operation(Actor::Ai, "reload-httpd").await
    ));
}

#[tokio::test]
async fn only_a_person_can_allow_from_now_on() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(
        engine
            .answer_operation_standing(Actor::Ai, None)
            .await
            .is_err(),
        "**AI が自分に恒久許可を出せる**"
    );
    assert!(engine.standing_allowances().await.is_empty());
}

#[tokio::test]
async fn an_operation_that_needs_a_password_is_never_allowed_from_now_on() {
    // **パスワードは保存しない**（D48）。だから毎回入れてもらう ——「今後も」は付けられない。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    std::fs::write(dir.path().join("connections.toml"), "version = 1\n").expect("一覧を書けない");
    allow(&dir);
    let engine = engine_in(&dir);
    // 繋いでいないので上げ方は「上げない」＝ needs_secret は立たない。ここでは問いの形だけを作る。
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    let asked = engine.operation_request().expect("問いが無い");
    assert!(!asked.needs_secret);
    // パスワードの要る問いに対する恒久許可は、実行体の通し試験（live.rs）で見る。
}

// --- AI が自分の提案を取り下げる（2026-11-27・別の席からの要望）---------------
//
// 提案は 1 件ずつしか出せません。要らなくなった提案が残ると、
// **人が画面で消すまで次を何も出せず**、人が出先だと作業が止まりました。
// 取り下げは人に問う範囲を**減らすだけ**なので、AI に任せます。

fn waiting(id: &str) -> OperationProposal {
    OperationProposal {
        id: id.into(),
        run: "sudo systemctl reload httpd".into(),
        description: "読み直させる".into(),
        max_per_hour: 2,
    }
}

#[tokio::test]
async fn withdrawing_the_waiting_proposal_lets_the_next_one_through() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    engine
        .propose_operation(Actor::Ai, waiting("old-one"))
        .await
        .expect("1 件目");
    assert!(
        engine
            .propose_operation(Actor::Ai, waiting("new-one"))
            .await
            .is_err(),
        "前提: 1 件ずつのはず"
    );

    engine
        .withdraw_proposal(Actor::Ai, "old-one")
        .await
        .expect("取り下げられない");

    assert!(engine.operation_proposal().is_none(), "提案が残っている");
    assert!(
        !dir.path().join("operations.toml").exists(),
        "**取り下げたのにファイルが出来ている**"
    );
    engine
        .propose_operation(Actor::Ai, waiting("new-one"))
        .await
        .expect("取り下げたのに次が出せない");
}

#[tokio::test]
async fn withdrawing_an_id_that_is_not_waiting_leaves_the_question_alone() {
    // **名指しした id だけを下げる。**別の提案を巻き添えにしない。
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let engine = engine_in(&dir);
    assert!(
        engine
            .withdraw_proposal(Actor::Ai, "nothing")
            .await
            .is_err(),
        "何も無いのに取り下げたことになっている"
    );

    engine
        .propose_operation(Actor::Ai, waiting("kept"))
        .await
        .expect("提案");
    assert!(
        engine.withdraw_proposal(Actor::Ai, "other").await.is_err(),
        "違う id で下げられた"
    );
    assert_eq!(
        engine.operation_proposal().map(|held| held.id),
        Some("kept".to_string())
    );
}

// --- AI が自分の「走らせてよいか」も取り下げる（2026-11-30・別の席からの要望）---
//
// 問いが残っていると、人が出先で［断る］を押せないあいだ画面に残り続けます。
// 案（propose_operation）と同じ口で、**AI が出した問いだけ**を下げます。

#[tokio::test]
async fn withdrawing_a_run_request_takes_the_question_off_the_screen() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;
    assert!(engine.operation_request().is_some(), "前提: 問いが出ている");

    engine
        .withdraw_proposal(Actor::Ai, "reload-httpd")
        .await
        .expect("取り下げられない");

    assert!(engine.operation_request().is_none(), "問いが残っている");
    // **下げたのは問いだけ。**許可に化けていないこと。
    assert!(
        matches!(
            engine.run_operation(Actor::Ai, "reload-httpd").await,
            Err(EngineError::OperationApprovalNeeded { .. })
        ),
        "**取り下げが許可に化けている**"
    );
}

#[tokio::test]
async fn withdrawing_another_id_leaves_the_run_request_alone() {
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    allow(&dir);
    let engine = engine_in(&dir);
    let _ = engine.run_operation(Actor::Ai, "reload-httpd").await;

    assert!(engine.withdraw_proposal(Actor::Ai, "other").await.is_err());
    assert_eq!(
        engine.operation_request().map(|asked| asked.id),
        Some("reload-httpd".to_string())
    );
}

// --- 登録済みの id の提案は居残らせない（実機・2026-12-09）-------------------------
//
// 人が登録したあとに AI が同じ id を出し直すと、提案が `waitingForProposal` に居残りました。
// 画面で押しても「既に在ります」で登録できず、**人には下げる手が断るしか無い**形でした。

#[tokio::test]
async fn proposing_an_id_that_is_already_registered_is_refused() {
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    engine
        .register_operation(&proposal("restart"))
        .expect("登録できない");

    let again = engine
        .propose_operation(Actor::Ai, proposal("restart"))
        .await;

    assert!(
        matches!(again, Err(EngineError::BadArgument(ref why)) if why.contains("restart")),
        "**登録済みの id の提案を受けた**: {again:?}"
    );
    assert!(
        engine.operation_proposal().is_none(),
        "登録済みの id の提案が居残っている"
    );
}

#[tokio::test]
async fn a_waiting_proposal_whose_id_got_registered_elsewhere_is_no_longer_waiting() {
    // 人が operations.toml を手で書いて同じ id を足した場合。
    let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let engine = engine_in(&dir);
    engine
        .propose_operation(Actor::Ai, proposal("restart"))
        .await
        .expect("提案が通らない");
    let other = tempfile::tempdir().expect("一時ディレクトリが作れない");
    let by_hand = engine_in(&other);
    by_hand
        .register_operation(&proposal("restart"))
        .expect("手で書く代わり");
    std::fs::copy(
        other.path().join("operations.toml"),
        dir.path().join("operations.toml"),
    )
    .expect("写せない");

    assert!(
        engine.operation_proposal().is_none(),
        "**登録済みになった提案が、まだ待っていることになっている**"
    );
}
