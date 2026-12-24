//! 実際に繋ぐテスト。
//!
//! **サーバーが無い環境でも走ります**（product-baseline §4）。
//! 建てるには `sh tools/test-server/up.sh`。

use std::sync::Arc;
use std::time::Duration;

use sshboard_band::{Actor, Band};
use sshboard_diag::Diagnostics;
use sshboard_ssh::{Auth, Landing, Refusal, SshError, SshSession, Target};
use sshboard_stream::OutputStream;

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";

fn target(pinned: Option<&str>) -> Target {
    Target {
        id: Some("local".into()),
        host: HOST.to_owned(),
        port: PORT,
        user: USER.to_owned(),
        pinned_fingerprint: pinned.map(str::to_owned),
        // **初見でも通るよう、known_hosts の代わりに指紋を渡す形で試す。**
        known_hosts: String::new(),
        // **既定は AI 拒否。**書き込みを試すテストだけが明示的に開ける。
        write_scope: sshboard_ssh::WriteScope::default(),
    }
}

/// その道具があるか。**無ければ飛ばす**（product-baseline §4）。
fn have(tool: &str) -> bool {
    std::process::Command::new(tool)
        .arg("--help")
        .output()
        .is_ok()
}

/// テスト用サーバーが建っていなければ、そのテストは飛ばす。
async fn server_is_up() -> bool {
    tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok()
}

#[tokio::test]
async fn a_first_time_host_is_refused_even_though_the_connection_succeeded() {
    // **ここが D6 の要。**繋がることと、信用してよいことは別。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let result = SshSession::connect(
        &target(None),
        &Auth::Agent,
        Band::new(),
        &Diagnostics::new(),
    )
    .await;

    match result {
        Err(SshError::UntrustedHost { seen, .. }) => {
            assert!(seen.fingerprint.starts_with("SHA256:"), "実際: {seen:?}");
            assert!(!seen.algorithm.is_empty());
        }
        other => panic!("初見のホストを通している: {other:?}", other = other.err()),
    }
}

#[tokio::test]
async fn a_pinned_host_connects_and_runs_a_command() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    // 初見で 1 回拒否されたときの指紋を使う。**人が確かめて登録する流れと同じ。**
    let expected = known_fingerprint().await.clone();
    let session = trusted_session(Band::new()).await;

    assert_eq!(session.host_key().fingerprint, expected);

    let ran = session
        .exec(Actor::Human, "echo sshboard-ok")
        .await
        .expect("コマンドが通らない");
    assert_eq!(ran.out.trim(), "sshboard-ok");
    assert!(ran.succeeded(), "{ran:?}");
}

#[tokio::test]
async fn stat_tells_apart_a_directory_and_a_file_and_carries_the_permissions() {
    // `list_directory` は名前と大きさしか返しません。**権限と更新日時は、
    // 「なぜ読めないのか」を人にも AI にも説明できる唯一の材料**です。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;

    let dir = session
        .stat(Actor::Human, "/etc")
        .await
        .expect("/etc を見られない");
    assert!(dir.is_dir, "実際: {dir:?}");

    let file = session
        .stat(Actor::Human, "/etc/hostname")
        .await
        .expect("/etc/hostname を見られない");
    assert!(!file.is_dir, "実際: {file:?}");
    // **8 進数で返す。**`33188` を見せられても、人は読めない。
    let mode = file.permissions.expect("権限が返っていない");
    assert!(mode.len() == 4, "8 進数 4 桁ではない: {mode}");
    assert!(file.modified.is_some(), "更新日時が返っていない");
}

#[tokio::test]
async fn stat_says_which_path_was_missing_instead_of_a_bare_failure() {
    // 「駄目でした」で終わらせない（product-baseline §17）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;

    let error = session
        .stat(Actor::Human, "/etc/there-is-no-such-file")
        .await
        .expect_err("無いファイルが通った");

    assert!(
        error.to_string().contains("there-is-no-such-file"),
        "どのパスの話か分からない: {error}"
    );
}

#[tokio::test]
async fn a_wrong_pin_is_refused() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let result = SshSession::connect(
        &target(Some("SHA256:definitely-not-it")),
        &Auth::Agent,
        Band::new(),
        &Diagnostics::new(),
    )
    .await;

    assert!(
        matches!(result, Err(SshError::UntrustedHost { .. })),
        "食い違う指紋で通している"
    );
}

#[tokio::test]
async fn every_command_reaches_the_band_before_it_answers() {
    // **見えないまま実行しない**（D16）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let band = Band::new();
    let mut subscriber = band.subscribe();
    let session = trusted_session(band).await;

    let running = tokio::spawn(async move { session.exec(Actor::Ai, "echo hi").await });
    let event = subscriber.recv().await.expect("帯へ出ていない");

    assert_eq!(event.line().actor(), Actor::Ai);
    assert_eq!(event.line().text(), "$ echo hi");
    event.ack();

    running
        .await
        .expect("パニック")
        .expect("コマンドが通らない");
}

#[tokio::test]
async fn a_command_can_be_fed_from_standard_input() {
    // **`exec` に標準入力が無いと、`sudo -S` へパスワードを渡せません**
    // （D48 / Issue #19）。渡す道はここしかありません ——
    // **コマンド行へ置くと `ps` で他人に見えます。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;

    let ran = session
        .exec_with_stdin(Actor::Human, "cat", Some("fed-from-stdin\n"))
        .await
        .expect("標準入力を渡せない");

    assert_eq!(ran.out.trim(), "fed-from-stdin");
    assert!(ran.succeeded(), "{ran:?}");
}

#[tokio::test]
async fn what_was_fed_in_never_reaches_the_band() {
    // **これが芯です**（D48）。帯は画面に出ます。
    // **入れたものが帯へ出たら、パスワードが画面と巻き戻しに残ります。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let band = Band::new();
    let mut subscriber = band.subscribe();
    let session = trusted_session(band).await;

    // **本物と同じ形。**`cat` は入れたものをそのまま返すので、
    // 「帯に出ない」ことと「確かに渡っている」ことを同時に見られます。
    let running = tokio::spawn(async move {
        session
            .exec_with_stdin(Actor::Ai, "cat > /dev/null", Some("hunter2-not-real\n"))
            .await
    });

    let event = subscriber.recv().await.expect("帯へ出ていない");
    let shown = event.line().text().to_owned();
    event.ack();

    assert_eq!(shown, "$ cat > /dev/null", "帯に出たもの: {shown}");
    assert!(
        !shown.contains("hunter2-not-real"),
        "**渡したものが帯へ出ている**: {shown}"
    );

    running
        .await
        .expect("パニック")
        .expect("コマンドが通らない");
}

/// テスト用サーバーの指紋。**1 回だけ調べて使い回す。**
///
/// 毎回調べると、テストの本数 × 2 本の接続が同時に飛び、
/// sshd の `MaxStartups`（既定 10）に弾かれる。**実際に弾かれた。**
static FINGERPRINT: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

async fn known_fingerprint() -> &'static String {
    FINGERPRINT
        .get_or_init(|| async {
            match SshSession::connect(
                &target(None),
                &Auth::Agent,
                Band::new(),
                &Diagnostics::new(),
            )
            .await
            {
                Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
                Ok(_) => panic!("初見のホストを通している"),
                // **接続失敗を「通した」と言わない。**エラー文は嘘をつかない
                Err(other) => panic!("繋げません: {other}"),
            }
        })
        .await
}

/// 登録済みとして繋ぐ。
async fn trusted_session(band: Band) -> SshSession {
    SshSession::connect(
        &target(Some(known_fingerprint().await)),
        &Auth::Agent,
        band,
        &Diagnostics::new(),
    )
    .await
    .expect("登録済みの指紋で繋がらない")
}

#[tokio::test]
async fn sftp_and_exec_run_on_the_same_session() {
    // **2 本目の接続を張らない**（PRD §4-1）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;

    let out = session
        .exec(Actor::Human, "whoami")
        .await
        .expect("exec が通らない");
    let entries = session
        .list_dir(Actor::Human, "/home/probe/app/logs")
        .await
        .expect("ls が通らない");

    assert_eq!(out.out.trim(), "probe");
    assert!(
        entries.iter().any(|e| e.name == "app.log"),
        "実際: {entries:?}"
    );
}

#[tokio::test]
async fn a_euc_jp_log_comes_back_as_bytes_not_mangled_text() {
    // **ここで文字コードを決めない**（Issue 002）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;
    let bytes = session
        .read_file(Actor::Human, "/var/log/japanese-euc.log")
        .await
        .expect("読めない");

    assert!(!bytes.is_empty());
    assert!(
        std::str::from_utf8(&bytes).is_err(),
        "EUC-JP のはずが UTF-8 として通っている（テスト用サーバーの前提が崩れている）"
    );
}

#[tokio::test]
async fn a_root_only_log_is_refused_rather_than_returning_nothing() {
    // **黙って空を返さない。**読めないことが分かる形で返る（D20 の前提）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;
    let result = session.read_file(Actor::Human, "/var/log/maillog").await;

    assert!(result.is_err(), "root しか読めないログが読めてしまっている");
}

#[tokio::test]
async fn following_a_log_feeds_both_faces_and_stops_when_the_human_stops_it() {
    // Issue 005 を実機で。**GUI は色付き / MCP は素。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    use sshboard_stream::OutputStream;
    use std::sync::Arc;

    let session = trusted_session(Band::new()).await;
    let stream = Arc::new(OutputStream::new());
    let mut raw = stream.subscribe_raw();
    let mut plain = stream.subscribe_plain();

    let following = {
        let stream = Arc::clone(&stream);
        tokio::spawn(async move {
            session
                .follow(Actor::Human, "/home/probe/app/logs/app.log", 5, stream)
                .await
        })
    };

    // 生の側には色が残り、素の側には残らない。
    let raw_chunk = tokio::time::timeout(std::time::Duration::from_secs(10), raw.recv())
        .await
        .expect("生の側へ来ない")
        .expect("閉じている");
    let plain_chunk = tokio::time::timeout(std::time::Duration::from_secs(10), plain.recv())
        .await
        .expect("素の側へ来ない")
        .expect("閉じている");

    assert!(raw_chunk.contains(&0x1b), "GUI 側の色が落ちている");
    assert!(
        !plain_chunk.contains('\x1b'),
        "MCP 側に ANSI が混ざっている: {plain_chunk:?}"
    );

    // 人が止めたら、その場で追うのをやめる（PRD §4-3）。
    stream.stop();
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(15), following).await;
    assert!(stopped.is_ok(), "止めたのに追い続けている");
}

// --- 書き込み（D22） ---------------------------------------------------------
// **AI の書き込みは囲いの中だけ。人は制限しない**（PRD §3）。

/// 書き込み許可つきで繋ぐ。
async fn writable_session(roots: &[&str]) -> SshSession {
    let scope = sshboard_ssh::WriteScope::under(roots).expect("囲いを作れない");
    let mut target = target(Some(known_fingerprint().await));
    target.write_scope = scope;
    SshSession::connect(&target, &Auth::Agent, Band::new(), &Diagnostics::new())
        .await
        .expect("登録済みの指紋で繋がらない")
}

#[tokio::test]
async fn a_human_upload_lands_on_the_server_and_reads_back_byte_for_byte() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = writable_session(&["/home/probe/upload"]).await;
    let path = "/home/probe/upload/human.bin";
    // 改行も非 ASCII も混ぜる。**テキストとして触ると壊れる中身で確かめる。**
    let payload: Vec<u8> = b"\x00\x01line1\nline2\r\n\xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e".to_vec();

    session
        .ensure_dir(Actor::Human, "/home/probe/upload")
        .await
        .expect("ディレクトリを作れない");
    session
        .upload(Actor::Human, path, &payload)
        .await
        .expect("上げられない");

    let back = session
        .read_file(Actor::Human, path)
        .await
        .expect("読み戻せない");
    assert_eq!(back, payload, "上げたものと落としたものが違う");
}

#[tokio::test]
async fn an_ai_upload_outside_the_allowed_directory_is_refused_before_it_touches_the_server() {
    // **ここが D22 の要。**許可の外は、サーバーへ届く前に断る。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = writable_session(&["/home/probe/upload"]).await;
    let outside = "/home/probe/elsewhere.bin";

    let refused = session.upload(Actor::Ai, outside, b"x").await;
    assert!(
        matches!(refused, Err(SshError::WriteRefused(_))),
        "囲いの外へ AI が書けてしまっている: {refused:?}"
    );

    // **本当に届いていないこと**を、サーバー側を見て確かめる。
    let listed = session
        .list_dir(Actor::Human, "/home/probe")
        .await
        .expect("一覧が取れない");
    assert!(
        !listed.iter().any(|e| e.name == "elsewhere.bin"),
        "断ったはずのファイルがサーバーにある"
    );
}

#[tokio::test]
async fn an_ai_upload_inside_the_allowed_directory_goes_through() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = writable_session(&["/home/probe/upload"]).await;
    session
        .ensure_dir(Actor::Ai, "/home/probe/upload/ai")
        .await
        .expect("囲いの中なのに作れない");
    session
        .upload(Actor::Ai, "/home/probe/upload/ai/ok.txt", b"ok")
        .await
        .expect("囲いの中なのに上げられない");

    let back = session
        .read_file(Actor::Human, "/home/probe/upload/ai/ok.txt")
        .await
        .expect("読み戻せない");
    assert_eq!(back, b"ok");
}

#[tokio::test]
async fn a_connection_without_a_write_scope_lets_the_human_write_but_not_the_ai() {
    // **既定は AI 拒否。**設定を忘れた接続で AI が書けてしまうのが一番まずい。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await; // write_scope は既定＝Denied
    let path = "/home/probe/upload/default.txt";

    session
        .ensure_dir(Actor::Human, "/home/probe/upload")
        .await
        .expect("人が作れない");
    session
        .upload(Actor::Human, path, b"human")
        .await
        .expect("人が制限されている");

    let refused = session.upload(Actor::Ai, path, b"ai").await;
    assert!(
        matches!(refused, Err(SshError::WriteRefused(_))),
        "囲い未設定で AI が書けてしまっている: {refused:?}"
    );
}

#[tokio::test]
async fn an_upload_reaches_the_band_before_it_is_written() {
    // **見えないまま書かない**（PRD §4-2・D16）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let band = Band::new();
    let mut watching = band.subscribe();

    let scope = sshboard_ssh::WriteScope::under(["/home/probe/upload"]).expect("囲い");
    let mut wanted = target(Some(known_fingerprint().await));
    wanted.write_scope = scope;
    let session = SshSession::connect(&wanted, &Auth::Agent, band, &Diagnostics::new())
        .await
        .expect("繋がらない");

    let writing = tokio::spawn(async move {
        session
            .ensure_dir(Actor::Ai, "/home/probe/upload")
            .await
            .expect("作れない");
        session
            .upload(Actor::Ai, "/home/probe/upload/seen.txt", b"seen")
            .await
    });

    // **書き込みが終わる前に**帯へ出ていること。受け取りを返さない限り先へ進まない。
    let mut seen = Vec::new();
    for _ in 0..2 {
        let event = tokio::time::timeout(std::time::Duration::from_secs(10), watching.recv())
            .await
            .expect("帯へ出ていない")
            .expect("帯が閉じている");
        assert_eq!(event.line().actor(), Actor::Ai);
        seen.push(event.line().text().to_string());
        event.ack();
    }

    let written = writing.await.expect("パニック").expect("上げられない");
    assert_eq!(written, 4);
    assert!(
        seen.iter().any(|l| l.contains("seen.txt")),
        "書き込みが帯に出ていない: {seen:?}"
    );
}

// --- 記録（診断ログ） -------------------------------------------------------

#[tokio::test]
async fn the_diagnostic_log_never_carries_the_host_or_the_user() {
    // **これが一番大事な検査です**（PRD §8 / CLAUDE.md 禁止事項 4）。
    // 記録は人が貼るものなので、接続先が混ざると、貼った瞬間に漏れます。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let diag = Diagnostics::new();

    // 失敗する道（初見のホスト）と、通る道の両方を通す。
    let mut first = target(None);
    first.id = Some("local".into());
    let _ = SshSession::connect(&first, &Auth::Agent, Band::new(), &diag).await;

    let mut trusted = target(Some(known_fingerprint().await));
    trusted.id = Some("local".into());
    let session = SshSession::connect(&trusted, &Auth::Agent, Band::new(), &diag)
        .await
        .expect("登録済みの指紋で繋がらない");
    let _ = session.exec(Actor::Human, "true").await;

    let rendered: String = diag
        .recent(200)
        .iter()
        .map(|event| event.render())
        .collect::<Vec<_>>()
        .join("\n");

    assert!(!rendered.is_empty(), "何も記録されていない");
    assert!(!rendered.contains(USER), "利用者名が記録に入っている");
    assert!(!rendered.contains(HOST), "ホストが記録に入っている");
    // 識別子は入ってよい。**どの接続の話かが分からないと読めない。**
    assert!(rendered.contains("local"), "どの接続の話か分からない");
}

#[tokio::test]
async fn a_first_time_host_leaves_a_record_that_says_what_to_do() {
    // 「繋がりません」だけでは、人も AI も手が出ない（**実際に出なかった**）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let diag = Diagnostics::new();
    let mut first = target(None);
    first.id = Some("local".into());

    let _ = SshSession::connect(&first, &Auth::Agent, Band::new(), &diag).await;

    let stopped = diag
        .recent(20)
        .into_iter()
        .find(|event| event.level == sshboard_diag::Level::Error)
        .expect("失敗が記録されていない");

    assert_eq!(stopped.stage, sshboard_diag::Stage::HostKey, "段階が違う");
    assert!(
        stopped.message.contains("SHA256:"),
        "指紋が無い: {stopped:?}"
    );
    let hint = stopped.hint.expect("次の一手が無い");
    assert!(hint.contains("指紋"), "何をすべきか言っていない: {hint}");
}

#[tokio::test]
async fn reaching_the_server_and_checking_its_key_are_recorded_as_separate_stages() {
    // **どこで止まったかを言えるようにする。**「繋がらない」は段階が違えば対処も違う。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let diag = Diagnostics::new();
    let mut trusted = target(Some(known_fingerprint().await));
    trusted.id = Some("local".into());
    let _ = SshSession::connect(&trusted, &Auth::Agent, Band::new(), &diag).await;

    let stages: Vec<_> = diag.recent(20).iter().map(|event| event.stage).collect();
    assert!(stages.contains(&sshboard_diag::Stage::Reach), "到達が無い");
    assert!(
        stages.contains(&sshboard_diag::Stage::HostKey),
        "ホスト鍵が無い"
    );
    assert!(stages.contains(&sshboard_diag::Stage::Auth), "認証が無い");
}

#[tokio::test]
async fn a_failing_command_is_not_reported_as_an_empty_success() {
    // **握り潰さない**（product-baseline §8）。
    //
    // `exec` は stdout しか拾っておらず、**stderr も終了コードも捨てていた。**
    // 入っていないコマンドを打つと「空の成功」に見える。実際に見えた —
    // テスト用サーバーに `uptime` が無く、何も返らないのに成功扱いだった。
    //
    // 端末（D29）はこの経路の上に載るので、ここで塞ぐ。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;

    let ran = session
        .exec(Actor::Human, "ls /definitely-not-here-sshboard")
        .await
        .expect("打てない");

    assert!(ran.out.trim().is_empty(), "stdout に何か出ている: {ran:?}");
    assert!(
        !ran.err.trim().is_empty(),
        "**stderr を捨てている。**失敗の理由が誰にも届かない: {ran:?}"
    );
    assert!(
        matches!(ran.status, Some(code) if code != 0),
        "**終了コードを捨てている。**失敗が成功と見分けられない: {ran:?}"
    );
}

#[tokio::test]
async fn a_command_that_works_reports_success() {
    // 逆も押さえる。**成功を失敗と見せない。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;

    let ran = session.exec(Actor::Human, "cal").await.expect("打てない");

    assert!(ran.out.contains("Su"), "cal の出力に見えない: {ran:?}");
    assert!(ran.err.trim().is_empty(), "余計な stderr: {ran:?}");
    assert_eq!(ran.status, Some(0));
}

// --- 端末（D29） -------------------------------------------------------------

/// 出力に目印が現れるまで待つ。**現れなければ落とす**（黙って通さない）。
async fn wait_for(stream: &Arc<OutputStream>, marker: &str) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let seen = stream.plain_tail();
        if seen.contains(marker) {
            return seen;
        }
        if std::time::Instant::now() > deadline {
            panic!("{marker} が出てこない。いま見えているもの:\n{seen}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_console_runs_a_real_shell_and_answers_what_is_typed() {
    // **端末の芯。**ここが通らなければ Tera Term の代わりにはならない。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;
    let stream = Arc::new(OutputStream::new());

    let console = session
        .open_console(Actor::Human, 80, 24, vec![Arc::clone(&stream)], None)
        .await
        .expect("シェルが開けない");

    // **打ったものが本当にシェルへ届くか。**
    console
        .type_in(b"echo sshboard-shell-ok\n")
        .await
        .expect("打てない");
    let seen = wait_for(&stream, "sshboard-shell-ok").await;
    assert!(seen.contains("sshboard-shell-ok"), "{seen}");

    // **窓の大きさを伝えられるか。**伝えないと vi や top が崩れる。
    // `tput` はコンテナに入っていないことがある（`uptime` と同じ）。
    // `stty size` は「行 列」を返すので、そちらで見る。
    console.resize(120, 40).await.expect("大きさを変えられない");
    tokio::time::sleep(Duration::from_millis(200)).await;
    console.type_in(b"stty size\n").await.expect("打てない");
    let seen = wait_for(&stream, "40 120").await;
    assert!(
        seen.contains("40 120"),
        "窓の大きさが伝わっていない:\n{seen}"
    );

    console.close().await;
}

#[tokio::test]
async fn closing_a_console_stops_it_answering() {
    // **止められることが要件**（D29 の停止ボタン）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;
    let stream = Arc::new(OutputStream::new());
    let console = session
        .open_console(Actor::Human, 80, 24, vec![Arc::clone(&stream)], None)
        .await
        .expect("シェルが開けない");

    console
        .type_in(b"echo before-close\n")
        .await
        .expect("打てない");
    wait_for(&stream, "before-close").await;

    console.close().await;

    // 閉じたあとに打っても、**返ってこない**。
    let _ = console.type_in(b"echo after-close\n").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !stream.plain_tail().contains("after-close"),
        "閉じたのに返事が来ている:\n{}",
        stream.plain_tail()
    );
}

/// パスワードで繋がること。
///
/// **`Auth::Key` も `Auth::Password` も、通しで一度も走っていませんでした。**
/// 実機テストは 11 か所すべて `Auth::Agent` で、
/// **鍵ファイルとパスワードの経路は未検証のまま配っていました**（2026-09-03 に指摘）。
///
/// 置き換える相手（WinSCP / Tera Term）の利用者の多くはパスワードで繋ぎます（PRD §0-4）。
/// **ここが通らなければ、狙った層は 1 人も使えません。**
#[tokio::test]
async fn a_password_gets_us_in() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let fingerprint = known_fingerprint().await.clone();
    let mut target = target(Some(&fingerprint));
    // パスワードでしか入れない利用者（`tools/test-server/Dockerfile`）。
    target.user = "pw".into();

    let session = SshSession::connect(
        &target,
        &Auth::Password {
            password: "sshboard-test-password".into(),
        },
        Band::new(),
        &Diagnostics::new(),
    )
    .await
    .expect("パスワードで繋がらない");

    let ran = session
        .exec(Actor::Human, "id -un")
        .await
        .expect("コマンドが通らない");
    assert_eq!(ran.out.trim(), "pw", "別の利用者で入っている");
}

/// **違うパスワードは通らないこと。**
///
/// 通ってしまったら、認証が効いていません。
#[tokio::test]
async fn a_wrong_password_is_refused() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let fingerprint = known_fingerprint().await.clone();
    let mut target = target(Some(&fingerprint));
    target.user = "pw".into();

    let result = SshSession::connect(
        &target,
        &Auth::Password {
            password: "まちがったパスワード".into(),
        },
        Band::new(),
        &Diagnostics::new(),
    )
    .await;

    assert!(
        matches!(result, Err(SshError::Authenticate(_))),
        "違うパスワードが通っている"
    );
}

/// **鍵ファイルで繋がること。**
///
/// `Auth::Key` も通しで一度も走っていませんでした。
/// 鍵の形式判定（D28 / D31）は単体で厚く見ているのに、
/// **その判定を使って実際に繋ぐ経路は未検証**でした。
#[tokio::test]
async fn a_key_file_gets_us_in() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    // `up.sh` が作る使い捨ての鍵。**実機の鍵とは無関係。**
    let key = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/test-server/.key");
    if !std::path::Path::new(key).exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }

    let fingerprint = known_fingerprint().await.clone();
    let session = SshSession::connect(
        &target(Some(&fingerprint)),
        &Auth::Key {
            path: key.to_string(),
            // `up.sh` の鍵はパスフレーズ無し。
            passphrase: None,
        },
        Band::new(),
        &Diagnostics::new(),
    )
    .await
    .expect("鍵ファイルで繋がらない");

    let ran = session
        .exec(Actor::Human, "id -un")
        .await
        .expect("コマンドが通らない");
    assert_eq!(ran.out.trim(), "probe");
}

/// **パスフレーズ付きの鍵で繋がること。**
///
/// 分岐は書いてありましたが、**動かしたことがありませんでした。**
/// パスフレーズを付けた複製をその場で作って試します。
#[tokio::test]
async fn a_key_with_a_passphrase_gets_us_in() {
    if !server_is_up().await || !have("ssh-keygen") {
        println!("サーバーか ssh-keygen がありません（想定内・飛ばします）");
        return;
    }
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/test-server/.key");
    if !std::path::Path::new(source).exists() {
        println!("使い捨ての鍵がありません（想定内・飛ばします）");
        return;
    }

    // **元の鍵を書き換えない。**複製にパスフレーズを掛けます。
    //
    // **中身だけを写します。**`fs::copy` は macOS では拡張属性まで写そうとし、
    // `com.apple.provenance` が付いたファイルで `Operation not permitted` に
    // なります（2026-10-02 にこの環境で踏みました）。
    // ここで見たいのはパスフレーズの扱いで、**属性の複写ではありません。**
    let dir = tempfile::tempdir().expect("一時ディレクトリ");
    let copy = dir.path().join("with-pass");
    let bytes = std::fs::read(source).expect("鍵を読めない");
    std::fs::write(&copy, bytes).expect("複製できない");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // **ssh-keygen は緩い権限の鍵を拒みます。**
        std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o600))
            .expect("権限を絞れない");
    }
    let done = std::process::Command::new("ssh-keygen")
        .args(["-p", "-P", "", "-N", "sshboard-pass", "-f"])
        .arg(&copy)
        .output()
        .expect("ssh-keygen が走らない");
    assert!(done.status.success(), "パスフレーズを掛けられない");

    let fingerprint = known_fingerprint().await.clone();
    let session = SshSession::connect(
        &target(Some(&fingerprint)),
        &Auth::Key {
            path: copy.to_string_lossy().into_owned(),
            passphrase: Some("sshboard-pass".into()),
        },
        Band::new(),
        &Diagnostics::new(),
    )
    .await
    .expect("パスフレーズ付きの鍵で繋がらない");

    let ran = session
        .exec(Actor::Human, "id -un")
        .await
        .expect("コマンドが通らない");
    assert_eq!(ran.out.trim(), "probe");
}

/// **返ってこないコマンドを、いつまでも待たない**（Issue #31・2026-10-01）。
///
/// 実運用の報告 ——
///
/// > リモートのコマンドに上限時間が無い。`channel.wait()` を無期限に待つ
///
/// 繋ぎに行く所には上限が在りました（`REACH_GIVE_UP_AFTER`）が、
/// **実行中の待ちには無い**ので、相手が黙ったまま返さないと**永久に待ちます。**
///
/// ## なぜ「全体の締め切り」にしないか
///
/// `run_operation` は、正しく何十分もかかることがあります。
/// **一律に切ると、正しい仕事を途中で殺します。**
/// 切るのは「**何も言ってこない時間**」です。喋り続けている限り待ちます。
#[tokio::test]
async fn a_silent_command_is_given_up_on_instead_of_waited_out() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;
    let started = std::time::Instant::now();

    // **何も出さずに眠る。**上限は 2 秒。
    let result = session
        .exec_capped(Actor::Human, "sleep 30", None, Duration::from_secs(2))
        .await;

    let waited = started.elapsed();
    assert!(
        waited < Duration::from_secs(10),
        "**{waited:?} 待ちました。**上限が効いていません"
    );
    match result {
        Err(error @ SshError::Silent { seconds: 2 }) => {
            let detail = error.to_string();
            assert!(
                detail.contains("2"),
                "上限の秒数が文に入っていない: {detail}"
            );
        }
        other => panic!("上限で終わっていない: {other:?}"),
    }
}

/// **喋っている間は切らない。**上限は「無音の長さ」であって、全体の締め切りではない。
#[tokio::test]
async fn a_chatty_command_is_not_cut_off_even_when_it_runs_longer_than_the_cap() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let session = trusted_session(Band::new()).await;

    // 1 秒おきに 4 回喋る（全体 4 秒）。上限は 2 秒。**切れてはいけない。**
    let out = session
        .exec_capped(
            Actor::Human,
            "for i in 1 2 3 4; do echo tick; sleep 1; done",
            None,
            Duration::from_secs(2),
        )
        .await
        .expect("喋っているのに切られた");

    assert_eq!(out.out.matches("tick").count(), 4, "実際: {out:?}");
}

#[tokio::test]
async fn an_authentication_that_fails_is_written_down() {
    // **Issue #33**（2026-10-03・0.1.17 / Windows 11）——
    //
    // > diagnostics を見ると、ホスト鍵の照合までは成功している。
    // > ところが**その直後に赤帯が `[object Object]` になり、接続が開かない**
    // > 失敗した段階が `diagnostics` に残らない（最後の行は host-key の info）
    //
    // **そのとおりでした。**鍵とパスワードの認証が失敗する経路に、
    // `diag` の行が 1 本もありませんでした。**ホスト鍵の後で記録が途切れます。**
    //
    // 追えない失敗は、直せない失敗です（Issue #10 の教訓）。
    // **何が起きたか分からないままでは、人も AI も次の一手を選べません。**
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }

    let fingerprint = known_fingerprint().await.clone();
    let mut target = target(Some(&fingerprint));
    target.user = "pw".into();

    let diag = Diagnostics::new();
    let result = SshSession::connect(
        &target,
        &Auth::Password {
            password: "まちがったパスワード".into(),
        },
        Band::new(),
        &diag,
    )
    .await;
    assert!(matches!(result, Err(SshError::Authenticate(_))));

    let said: Vec<String> = diag.recent(50).iter().map(|event| event.render()).collect();
    let all = said.join("\n");

    // **認証で落ちたことが残る。**ホスト鍵の行で終わらない。
    assert!(
        said.iter()
            .any(|line| line.contains("認証") && line.contains("失敗")),
        "**認証の失敗が記録に残っていない**（Issue #33 の形）\n{all}"
    );
    // **次の一手が付いている**（product-baseline §17）。
    assert!(all.contains("→"), "失敗に次の一手が付いていない\n{all}");
    // **秘密も接続先も残さない**（PRD §8 / D14）。
    assert!(
        !all.contains("まちがったパスワード"),
        "**打ったものが記録に残った**\n{all}"
    );
    assert!(!all.contains(HOST), "記録に接続先が入っている\n{all}");
}

// --- sudo -S にパスワードが届くこと（実機の報告・2026-10-23）-----------------
//
// 実機（Windows）で `become = "ask"` が動きませんでした ——
// 人が画面にパスワードを入れたのに、sudo は
//
// ```text
// 残念、また試してください。
// sudo: パスワードが与えられませんでした
// sudo: 1 回パスワード試行を間違えました
// ```
//
// **この 3 行は「空を食わせた」と「違う字を食わせた」で同じ**です
// （engine.rs の注釈どおり）。経路を読むだけでは決着しません。
//
// `cat` へ食わせる試験は通っていました。**sudo へ食わせる試験は無かった。**
// テスト用サーバーには**パスワード必須の sudo**（`pw`・`NOPASSWD` 無し）が
// 在るので、**経路をそのまま再現します。**

/// `pw` でパスワード認証して繋ぐ。**sudo はパスワードを求めます**（Dockerfile）。
async fn as_pw() -> Option<SshSession> {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return None;
    }
    let fingerprint = known_fingerprint().await.clone();
    let mut target = target(Some(&fingerprint));
    target.user = "pw".into();
    Some(
        SshSession::connect(
            &target,
            &Auth::Password {
                password: "sshboard-test-password".into(),
            },
            Band::new(),
            &Diagnostics::new(),
        )
        .await
        .expect("パスワードで繋がらない"),
    )
}

#[tokio::test]
async fn a_password_fed_on_stdin_reaches_sudo() {
    // **本命。**人が入れた文字が、そのまま sudo に届くこと。
    // 実機の症状がここで出るなら、SSH 層の問題。出ないなら上流。
    let Some(session) = as_pw().await else { return };

    // **実際の組み立てと同じ文字列**（`elevated(.., Ask)` が作るもの）。
    // ここを手で書き換えると、実物と違うものを試すことになります。
    let ran = session
        .exec_with_stdin(
            Actor::Ai,
            "sudo -S -p '' id -u",
            Some("sshboard-test-password\n"),
        )
        .await
        .expect("コマンドが通らない");

    assert_eq!(
        ran.out.trim(),
        "0",
        "**root になれていません。**stdout={:?} stderr={:?}",
        ran.out,
        ran.err
    );
}

#[tokio::test]
async fn a_wrong_password_on_stdin_gives_the_three_lines() {
    // **実機で出た 3 行を、こちらでも出す。**
    // 「違う字を食わせた」側が本当にこの形になることを押さえておきます ——
    // 診断の「秘密を渡しました」と合わせて読めば、**打ち間違いか経路か**が割れます。
    let Some(session) = as_pw().await else { return };

    let ran = session
        .exec_with_stdin(
            Actor::Ai,
            "sudo -S -p '' id -u",
            Some("this-is-not-the-password\n"),
        )
        .await
        .expect("コマンド自体は返るはず（失敗で）");

    assert_ne!(ran.out.trim(), "0", "違うパスワードで root になれている");
    // 言語によって文言は変わるので、**どちらかの形**が在ればよい。
    let said = ran.err.to_lowercase();
    assert!(
        said.contains("incorrect password")
            || said.contains("間違え")
            || said.contains("try again"),
        "sudo の断りが出ていない: {:?}",
        ran.err
    );
}

#[tokio::test]
async fn an_empty_stdin_does_not_hang_sudo() {
    // **空で閉じれば、その場で落ちて返る**（engine.rs の前提）。
    // ここが固まるなら、`-S` に空を渡す作りは成り立ちません。
    let Some(session) = as_pw().await else { return };

    let ran = tokio::time::timeout(
        Duration::from_secs(20),
        session.exec_with_stdin(Actor::Ai, "sudo -S -p '' id -u", Some("\n")),
    )
    .await
    .expect("**空の入力で sudo が固まりました**")
    .expect("コマンド自体は返るはず（失敗で）");
    assert_ne!(ran.out.trim(), "0");
}

/// **「認証が通りました」を 1 回だけ書く**（オーナーの画面・2026-10-26）。
///
/// 同じ時刻に 2 行出ていました。診断は人が issue へ貼る物なので、
/// **同じ事実が 2 回あると「2 回認証した」と読まれます。**
#[tokio::test]
async fn a_successful_login_is_recorded_once() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let fingerprint = known_fingerprint().await.clone();
    let mut target = target(Some(&fingerprint));
    target.user = "pw".into();
    let diag = Diagnostics::new();

    let _session = SshSession::connect(
        &target,
        &Auth::Password {
            password: "sshboard-test-password".into(),
        },
        Band::new(),
        &diag,
    )
    .await
    .expect("パスワードで繋がらない");

    let said = diag
        .recent(50)
        .into_iter()
        .filter(|event| event.message == "認証が通りました")
        .count();
    assert_eq!(said, 1, "「認証が通りました」が {said} 回出ている");
}

// --- 読む量に上限を付ける ------------------------------------------------------

/// **終わらないファイルを読ませても、上限で止まる。**
///
/// 丸ごと読んでから大きさを見ると、`/dev/zero` や巨大なログでメモリを使い切る。
/// 上限より 1 バイトだけ多く返す（**超えたことが呼ぶ側に分かる最小の量**）。
#[tokio::test]
async fn a_capped_read_stops_at_the_cap_even_when_the_file_never_ends() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;

    let bytes = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        session.read_file_capped(Actor::Ai, "/dev/zero", 1024),
    )
    .await
    .expect("上限で止まらず、読み続けている")
    .expect("読めない");

    assert_eq!(bytes.len(), 1025, "上限 + 1 バイトで止まっていない");
}

#[tokio::test]
async fn a_capped_read_returns_a_small_file_whole() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let session = trusted_session(Band::new()).await;

    let whole = session
        .read_file(Actor::Human, "/var/log/japanese-euc.log")
        .await
        .expect("読めない");
    let capped = session
        .read_file_capped(Actor::Human, "/var/log/japanese-euc.log", 8 * 1024 * 1024)
        .await
        .expect("読めない");

    assert_eq!(capped, whole, "上限に届かないファイルが欠けている");
}

// --- 囲いは、リンクを解いたあとの場所で見る --------------------------------------
//
// 文字列だけで見ると、囲いの中に在るシンボリックリンク 1 本で、AI の書き込みが外へ届く
// （`root/config.yml -> /etc/app/config.yml`・`root/current -> /opt/x`）。

fn fresh(prefix: &str) -> String {
    // **時刻だけでは重なる**（2026-12-23）。macOS の時計はマイクロ秒刻みで、並んで走る試験が
    // 同じ名前の場所を掴み、人がリンク越しに書いた物が別の試験の「囲いの外」に現れた。
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{prefix}-{}-{nanos}-{seq}", std::process::id())
}

/// 囲い（`…/root`）と、その隣の囲いの外（`…/outside`）を作って繋ぐ。
/// 外には `kept.txt`（中身 `original`）を置く。
async fn fenced() -> (SshSession, String, String) {
    let base = format!("/home/probe/upload/{}", fresh("links"));
    let (root, outside) = (format!("{base}/root"), format!("{base}/outside"));
    let session = writable_session(&[&root]).await;
    let made = session
        .exec(
            Actor::Human,
            &format!("mkdir -p {root} {outside} && printf original > {outside}/kept.txt"),
        )
        .await
        .expect("下ごしらえができない");
    assert_eq!(made.status, Some(0), "下ごしらえが失敗: {}", made.err);
    (session, root, outside)
}

async fn sh(session: &SshSession, command: &str) -> String {
    let ran = session.exec(Actor::Human, command).await.expect("打てない");
    assert_eq!(ran.status, Some(0), "{command} が失敗: {}", ran.err);
    ran.out
}

fn refused_as(result: Result<impl std::fmt::Debug, SshError>, expected: Refusal, what: &str) {
    match result {
        // 辿った先（`resolved`）はサーバーの解き方で綴りが変わるので、断った理由の種類で比べる。
        Err(SshError::WriteRefused(why)) => assert_eq!(
            std::mem::discriminant(&why),
            std::mem::discriminant(&expected),
            "{what}: {why:?}"
        ),
        other => panic!("{what}: 断っていない {other:?}"),
    }
}

#[tokio::test]
async fn an_ai_write_onto_a_symlink_is_refused_and_the_target_is_untouched() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (session, root, outside) = fenced().await;
    sh(
        &session,
        &format!("ln -s {outside}/kept.txt {root}/config.yml"),
    )
    .await;
    // 先の無いリンクも同じ（辿ると、外に新しいファイルができる）。
    sh(
        &session,
        &format!("ln -s {outside}/new.txt {root}/dangling.yml"),
    )
    .await;

    refused_as(
        session
            .upload(Actor::Ai, &format!("{root}/config.yml"), b"overwritten")
            .await,
        Refusal::Symlink,
        "リンクへの上書き",
    );
    refused_as(
        session
            .upload(Actor::Ai, &format!("{root}/dangling.yml"), b"created")
            .await,
        Refusal::Symlink,
        "先の無いリンクへの書き込み",
    );
    refused_as(
        session
            .remove_file(Actor::Ai, &format!("{root}/config.yml"))
            .await,
        Refusal::Symlink,
        "リンクの削除",
    );
    refused_as(
        session
            .rename_file(
                Actor::Ai,
                &format!("{root}/config.yml"),
                &format!("{root}/moved.yml"),
            )
            .await,
        Refusal::Symlink,
        "リンクの改名",
    );

    let listed = sh(&session, &format!("cat {outside}/kept.txt; ls {outside}")).await;
    assert_eq!(listed, "originalkept.txt\n", "囲いの外が変わっている");
}

#[tokio::test]
async fn an_ai_write_through_a_symlinked_directory_is_refused() {
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (session, root, outside) = fenced().await;
    sh(
        &session,
        &format!("ln -s {outside} {root}/current && printf mine > {root}/mine.txt"),
    )
    .await;
    let through = format!("{root}/current");

    // **断った返事に、辿った先が書いてある**（人が次に何を許せばよいか分かるように）。
    let real_outside = sh(&session, &format!("realpath {outside}")).await;
    match session
        .upload(Actor::Ai, &format!("{through}/named.txt"), b"x")
        .await
    {
        Err(SshError::WriteRefused(Refusal::ResolvesOutsideScope { resolved })) => assert_eq!(
            resolved,
            format!("{}/named.txt", real_outside.trim()),
            "辿った先が違う"
        ),
        other => panic!("辿った先で断っていない: {other:?}"),
    }

    refused_as(
        session
            .upload(Actor::Ai, &format!("{through}/planted.txt"), b"x")
            .await,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "リンクの先への書き込み",
    );
    refused_as(
        session
            .ensure_dir(Actor::Ai, &format!("{through}/made/deeper"))
            .await,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "リンクの先でのディレクトリ作成",
    );
    refused_as(
        session
            .remove_file(Actor::Ai, &format!("{through}/kept.txt"))
            .await,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "リンクの先の削除",
    );
    refused_as(
        session
            .rename_file(
                Actor::Ai,
                &format!("{root}/mine.txt"),
                &format!("{through}/mine.txt"),
            )
            .await,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "リンクの先への持ち出し",
    );
    refused_as(
        session
            .rename_file(
                Actor::Ai,
                &format!("{through}/kept.txt"),
                &format!("{root}/taken.txt"),
            )
            .await,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "リンクの先からの持ち込み",
    );

    let listed = sh(&session, &format!("cat {outside}/kept.txt; ls {outside}")).await;
    assert_eq!(listed, "originalkept.txt\n", "囲いの外が変わっている");
}

#[tokio::test]
async fn a_write_root_that_is_itself_a_symlink_still_takes_ai_writes() {
    // **人が書き込み先に指したのがリンクのことはある**（`…/current` など）。
    // 人が名指しした場所なので、解いた先を囲いとして扱う。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let base = format!("/home/probe/upload/{}", fresh("linked-root"));
    let (real, link) = (format!("{base}/releases/1"), format!("{base}/current"));
    let session = writable_session(&[&link]).await;
    sh(&session, &format!("mkdir -p {real} && ln -s {real} {link}")).await;

    session
        .ensure_dir(Actor::Ai, &format!("{link}/conf"))
        .await
        .expect("リンクで指した書き込み先にディレクトリを作れない");
    session
        .upload(Actor::Ai, &format!("{link}/conf/app.yml"), b"ok")
        .await
        .expect("リンクで指した書き込み先へ書けない");
    session
        .rename_file(
            Actor::Ai,
            &format!("{link}/conf/app.yml"),
            &format!("{link}/conf/app.yml.bak"),
        )
        .await
        .expect("改名できない");
    session
        .remove_file(Actor::Ai, &format!("{link}/conf/app.yml.bak"))
        .await
        .expect("消せない");
}

#[tokio::test]
async fn a_person_still_writes_through_symlinks() {
    // **人（GUI）は制限しない。**普通の SFTP クライアントと同じに動く。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (session, root, outside) = fenced().await;
    sh(
        &session,
        &format!("ln -s {outside}/kept.txt {root}/config.yml"),
    )
    .await;

    session
        .upload(Actor::Human, &format!("{root}/config.yml"), b"by hand")
        .await
        .expect("人がリンク越しに書けない");

    assert_eq!(
        sh(&session, &format!("cat {outside}/kept.txt")).await,
        "by hand"
    );
}

#[tokio::test]
async fn the_links_inside_the_write_roots_say_where_they_land() {
    // **設定の画面で、許した場所の中のリンクがどこへ着くかを見せる**ための答え。
    // 判定は AI を断るときと同じ（サーバーの realpath と `WriteScope`）。
    if !server_is_up().await {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
        return;
    }
    let (session, root, outside) = fenced().await;
    sh(
        &session,
        &format!(
            "mkdir -p {root}/sub && ln -s {outside} {root}/current && ln -s sub {root}/inner \
             && ln -s /nope-{} {root}/gone",
            fresh("x")
        ),
    )
    .await;
    let real_outside = sh(&session, &format!("realpath {outside}")).await;
    let real_root = sh(&session, &format!("realpath {root}")).await;
    let asked = [
        format!("{root}/current"),
        format!("{root}/inner"),
        format!("{root}/gone"),
    ];

    let landed = session
        .where_links_land(Actor::Human, &asked)
        .await
        .expect("解けない");

    assert_eq!(landed.len(), 3, "実際: {landed:?}");
    assert_eq!(landed[0].path, asked[0]);
    assert_eq!(landed[0].spelled.as_deref(), Some(outside.as_str()));
    assert_eq!(
        landed[0].lands,
        Landing::Outside {
            real: real_outside.trim().to_string()
        },
        "外へ出るリンクを外と言っていない"
    );
    assert_eq!(landed[1].spelled.as_deref(), Some("sub"));
    assert_eq!(
        landed[1].lands,
        Landing::Inside {
            real: format!("{}/sub", real_root.trim())
        },
        "中に着くリンクを中と言っていない"
    );
    assert_eq!(landed[2].lands, Landing::Nowhere, "先が無いリンク");
}
