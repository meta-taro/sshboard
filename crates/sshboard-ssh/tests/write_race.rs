//! 確かめてから書くまでのあいだに、サーバーの上で物が入れ替わったとき。
//!
//! AI の書き込みは、リンクを解いた先で囲いを確かめてから書く。**その 2 つのあいだに、
//! 最後の名前や親のディレクトリが、囲いの外を指すリンクへ差し替わる**ことがある
//! （別の利用者・配備の道具・走っている処理）。差し替えは、書き込みの区切りに置いた
//! 継ぎ目から、もう 1 本の接続で起こす。
//!
//! **サーバーが無い環境でも走ります**（飛ばします）。建てるには `sh tools/test-server/up.sh`。

use std::sync::Arc;

use sshboard_band::{Actor, Band};
use sshboard_diag::Diagnostics;
use sshboard_ssh::{Auth, Refusal, SshError, SshSession, Target, WriteScope, WriteStep};

const HOST: &str = "127.0.0.1";
const PORT: u16 = 2222;
const USER: &str = "probe";

/// 同時に張る接続を抑える（sshd の `MaxStartups` に弾かれないように、1 本ずつ走らせる）。
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static FINGERPRINT: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();

fn target(pinned: Option<&str>, roots: &[&str]) -> Target {
    Target {
        id: Some("local".into()),
        host: HOST.to_owned(),
        port: PORT,
        user: USER.to_owned(),
        pinned_fingerprint: pinned.map(str::to_owned),
        known_hosts: String::new(),
        write_scope: WriteScope::under(roots).expect("囲いを作れない"),
    }
}

async fn server_is_up() -> bool {
    let up = tokio::net::TcpStream::connect((HOST, PORT)).await.is_ok();
    if !up {
        println!("テスト用サーバーが建っていません（想定内・飛ばします）");
    }
    up
}

async fn session(roots: &[&str]) -> SshSession {
    let fingerprint = FINGERPRINT
        .get_or_init(|| async {
            let first = SshSession::connect(
                &target(None, &[]),
                &Auth::Agent,
                Band::new(),
                &Diagnostics::new(),
            )
            .await;
            match first {
                Err(SshError::UntrustedHost { seen, .. }) => seen.fingerprint,
                Ok(_) => panic!("初見のホストを通している"),
                Err(other) => panic!("繋げません: {other}"),
            }
        })
        .await;
    SshSession::connect(
        &target(Some(fingerprint), roots),
        &Auth::Agent,
        Band::new(),
        &Diagnostics::new(),
    )
    .await
    .expect("登録済みの指紋で繋がらない")
}

async fn sh(session: &SshSession, command: &str) -> String {
    let ran = session.exec(Actor::Human, command).await.expect("打てない");
    assert_eq!(ran.status, Some(0), "{command} が失敗: {}", ran.err);
    ran.out
}

/// 囲い（`…/root`）と、その隣の囲いの外（`…/outside`）。外には `kept.txt`（中身 `original`）。
struct Fenced {
    ai: SshSession,
    /// 差し替えを起こす側。**AI の書き込みとは別の接続**（別の利用者・別の処理の代わり）。
    other: Arc<SshSession>,
    root: String,
    outside: String,
}

async fn fenced(prefix: &str) -> Fenced {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let base = format!("/home/probe/upload/{prefix}-{}-{nanos}", std::process::id());
    let (root, outside) = (format!("{base}/root"), format!("{base}/outside"));
    let ai = session(&[&root]).await;
    let other = Arc::new(session(&[]).await);
    sh(
        &other,
        &format!("mkdir -p {root}/sub {outside} && printf original > {outside}/kept.txt"),
    )
    .await;
    Fenced {
        ai,
        other,
        root,
        outside,
    }
}

impl Fenced {
    /// AI の書き込みが `step` に着いたら、サーバーの上で `command` を走らせる。
    fn swap_at(&self, step: WriteStep, command: String) {
        let other = self.other.clone();
        self.ai.on_write_step(Arc::new(move |reached| {
            let (other, command) = (other.clone(), command.clone());
            Box::pin(async move {
                if reached == step {
                    sh(&other, &command).await;
                }
            })
        }));
    }

    /// 囲いの外が、下ごしらえのままか（`kept.txt` 1 つ・中身 `original`）。
    async fn outside_is_untouched(&self, what: &str) {
        let seen = sh(
            &self.other,
            &format!("cat {0}/kept.txt; ls -A {0}", self.outside),
        )
        .await;
        assert_eq!(seen, "originalkept.txt\n", "{what}: 囲いの外が変わっている");
    }

    async fn listing(&self, dir: &str) -> String {
        sh(&self.other, &format!("ls -A {dir}")).await
    }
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

// --- 上げる -------------------------------------------------------------------

#[tokio::test]
async fn a_name_swapped_for_a_link_after_the_check_does_not_carry_an_ai_upload_outside() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-name").await;
    let (root, outside) = (&f.root, &f.outside);
    f.swap_at(
        WriteStep::Checked,
        format!("ln -s {outside}/kept.txt {root}/new.txt"),
    );

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/new.txt"), b"planted")
            .await;

    refused_as(result, Refusal::Symlink, "確かめたあとに現れたリンク");
    f.outside_is_untouched("確かめたあとに現れたリンク").await;
    // **断ったのに、仮のファイルを残さない。**
    assert_eq!(f.listing(root).await, "new.txt\nsub\n");
}

#[tokio::test]
async fn an_existing_file_swapped_for_a_link_after_the_check_is_not_written_through() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-existing").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(&f.other, &format!("printf old > {root}/app.yml")).await;
    f.swap_at(
        WriteStep::Checked,
        format!("rm {root}/app.yml && ln -s {outside}/kept.txt {root}/app.yml"),
    );

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/app.yml"), b"planted")
            .await;

    refused_as(
        result,
        Refusal::Symlink,
        "上書きの宛先がリンクへ差し替わった",
    );
    f.outside_is_untouched("上書きの宛先がリンクへ差し替わった")
        .await;
    assert_eq!(f.listing(root).await, "app.yml\nsub\n");
}

#[tokio::test]
async fn a_link_that_appears_just_before_the_final_move_is_not_written_through() {
    // 仮の名前へ書き終えて、もう一度確かめた**あと**。残るのは「名前を移す」1 回だけで、
    // それはリンクを辿らない（在る名前を潰さずに失敗する）。
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-move").await;
    let (root, outside) = (&f.root, &f.outside);
    f.swap_at(
        WriteStep::Staged,
        format!("ln -s {outside}/kept.txt {root}/new.txt"),
    );

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/new.txt"), b"planted")
            .await;

    refused_as(result, Refusal::Symlink, "移す直前に現れたリンク");
    f.outside_is_untouched("移す直前に現れたリンク").await;
    assert_eq!(f.listing(root).await, "new.txt\nsub\n");
}

#[tokio::test]
async fn a_parent_swapped_for_a_link_after_the_check_does_not_carry_an_ai_upload_outside() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-parent").await;
    let (root, outside) = (&f.root, &f.outside);
    f.swap_at(
        WriteStep::Checked,
        format!("mv {root}/sub {root}/sub.real && ln -s {outside} {root}/sub"),
    );

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/sub/new.txt"), b"planted")
            .await;

    refused_as(
        result,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "親がリンクへ差し替わった",
    );
    // **中身は 1 バイトも外へ出ていない。空の仮ファイルも片付けてある。**
    f.outside_is_untouched("親がリンクへ差し替わった").await;
}

#[tokio::test]
async fn a_parent_swapped_just_before_the_final_move_does_not_carry_an_ai_upload_outside() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-parent-late").await;
    let (root, outside) = (&f.root, &f.outside);
    f.swap_at(
        WriteStep::Staged,
        format!("mv {root}/sub {root}/sub.real && ln -s {outside} {root}/sub"),
    );

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/sub/new.txt"), b"planted")
            .await;

    // 仮のファイルは元のディレクトリに在る。差し替わった先には無いので、移せない。
    assert!(result.is_err(), "通している: {result:?}");
    f.outside_is_untouched("移す直前に親が差し替わった").await;
}

#[tokio::test]
async fn an_ai_upload_replaces_the_name_and_does_not_write_into_the_old_file() {
    // 上書きは「新しいファイルを、その名前へ入れ替える」。古いファイルの中へは書かない。
    // 同じ中身を囲いの外から指している名前（ハードリンク）があっても、そちらは変わらない。
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("replace").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(
        &f.other,
        &format!(
            "printf original > {root}/app.yml && chmod 640 {root}/app.yml \
             && rm {outside}/kept.txt && ln {root}/app.yml {outside}/kept.txt"
        ),
    )
    .await;

    let written =
        f.ai.upload(Actor::Ai, &format!("{root}/app.yml"), b"new")
            .await
            .expect("囲いの中の上書きが通らない");

    assert_eq!(written, 3);
    assert_eq!(
        sh(&f.other, &format!("cat {root}/app.yml")).await,
        "new",
        "上書きされていない"
    );
    f.outside_is_untouched("囲いの外から同じ中身を指す名前")
        .await;
    // **権限は元のまま。**仮のファイルも退避も残さない。
    assert_eq!(
        sh(&f.other, &format!("stat -c %a {root}/app.yml")).await,
        "640\n"
    );
    assert_eq!(f.listing(root).await, "app.yml\nsub\n");
}

#[tokio::test]
async fn an_ai_upload_still_overwrites_a_file_whose_directory_takes_no_new_files() {
    // ディレクトリには作れないが、ファイルには書ける（設定ファイルによくある形）。
    // 仮の名前を作れないので、その場で書く。**開いたあとにもう一度確かめてから。**
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("locked-dir").await;
    let root = &f.root;
    sh(
        &f.other,
        &format!("printf a-longer-old-body > {root}/sub/app.yml && chmod 555 {root}/sub"),
    )
    .await;

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/sub/app.yml"), b"new")
            .await;
    let body = sh(&f.other, &format!("cat {root}/sub/app.yml")).await;
    sh(&f.other, &format!("chmod 755 {root}/sub")).await;

    result.expect("作れないディレクトリの中の、書けるファイルへ書けない");
    assert_eq!(body, "new", "古い中身が残っている");
}

#[tokio::test]
async fn a_new_file_in_a_directory_that_takes_no_new_files_is_refused_by_the_server() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("locked-dir-new").await;
    let root = &f.root;
    sh(&f.other, &format!("chmod 555 {root}/sub")).await;

    let result =
        f.ai.upload(Actor::Ai, &format!("{root}/sub/new.txt"), b"new")
            .await;
    sh(&f.other, &format!("chmod 755 {root}/sub")).await;

    assert!(
        matches!(result, Err(SshError::ServerRefusedWrite { .. })),
        "サーバーの権限で断られた、と言っていない: {result:?}"
    );
}

#[tokio::test]
async fn an_ai_upload_onto_a_directory_is_refused_and_the_directory_stays() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("onto-dir").await;
    let root = &f.root;

    let result = f.ai.upload(Actor::Ai, &format!("{root}/sub"), b"x").await;

    assert!(result.is_err(), "ディレクトリへ上げられている");
    assert_eq!(f.listing(root).await, "sub\n");
}

#[tokio::test]
async fn a_person_still_overwrites_in_place() {
    // **人（GUI）は変えない。**その場で書くので、同じ中身を指す別の名前にも届く。
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("person").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(
        &f.other,
        &format!("printf old > {root}/app.yml && ln {root}/app.yml {outside}/hard.txt"),
    )
    .await;

    f.ai.upload(Actor::Human, &format!("{root}/app.yml"), b"by hand")
        .await
        .expect("人が上書きできない");

    assert_eq!(
        sh(&f.other, &format!("cat {outside}/hard.txt")).await,
        "by hand"
    );
    assert_eq!(f.listing(root).await, "app.yml\nsub\n");
}

// --- 作る・名前を変える・消す ----------------------------------------------------
//
// どれも**名前そのもの**に働き、最後の名前がリンクでも辿らない。

#[tokio::test]
async fn a_parent_swapped_for_a_link_after_the_check_leaves_no_ai_directory_outside() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-mkdir").await;
    let (root, outside) = (&f.root, &f.outside);
    f.swap_at(
        WriteStep::Checked,
        format!("mv {root}/sub {root}/sub.real && ln -s {outside} {root}/sub"),
    );

    let result =
        f.ai.ensure_dir(Actor::Ai, &format!("{root}/sub/made/deeper"))
            .await;

    refused_as(
        result,
        Refusal::ResolvesOutsideScope {
            resolved: String::new(),
        },
        "作る途中で親が差し替わった",
    );
    f.outside_is_untouched("作る途中で親が差し替わった").await;
}

#[tokio::test]
async fn a_rename_target_swapped_for_a_link_after_the_check_is_not_overwritten() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-rename-to").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(&f.other, &format!("printf mine > {root}/mine.txt")).await;
    f.swap_at(
        WriteStep::Checked,
        format!("ln -s {outside}/kept.txt {root}/moved.txt"),
    );

    let result =
        f.ai.rename_file(
            Actor::Ai,
            &format!("{root}/mine.txt"),
            &format!("{root}/moved.txt"),
        )
        .await;

    assert!(result.is_err(), "リンクの在る名前へ移している: {result:?}");
    f.outside_is_untouched("改名の宛先がリンクへ差し替わった")
        .await;
    assert_eq!(sh(&f.other, &format!("cat {root}/mine.txt")).await, "mine");
}

#[tokio::test]
async fn a_rename_source_swapped_for_a_link_after_the_check_moves_only_the_link() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-rename-from").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(&f.other, &format!("printf mine > {root}/mine.txt")).await;
    f.swap_at(
        WriteStep::Checked,
        format!("rm {root}/mine.txt && ln -s {outside}/kept.txt {root}/mine.txt"),
    );

    // 通っても断ってもよい。**動くのはリンクという名前だけで、外の物は動かない。**
    let _moved_or_refused =
        f.ai.rename_file(
            Actor::Ai,
            &format!("{root}/mine.txt"),
            &format!("{root}/moved.txt"),
        )
        .await;

    f.outside_is_untouched("改名の元がリンクへ差し替わった")
        .await;
}

#[tokio::test]
async fn a_file_swapped_for_a_link_after_the_check_is_removed_as_a_link_only() {
    let _one = ONE_AT_A_TIME.lock().await;
    if !server_is_up().await {
        return;
    }
    let f = fenced("race-remove").await;
    let (root, outside) = (&f.root, &f.outside);
    sh(&f.other, &format!("printf mine > {root}/mine.txt")).await;
    f.swap_at(
        WriteStep::Checked,
        format!("rm {root}/mine.txt && ln -s {outside}/kept.txt {root}/mine.txt"),
    );

    // 通っても断ってもよい。**消えるのはリンクという名前だけで、外の物は消えない。**
    let _removed_or_refused =
        f.ai.remove_file(Actor::Ai, &format!("{root}/mine.txt"))
            .await;

    f.outside_is_untouched("消す相手がリンクへ差し替わった")
        .await;
}
