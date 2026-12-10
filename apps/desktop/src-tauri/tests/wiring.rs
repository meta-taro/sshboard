//! **起動時に回すものが、本当に回されているか**（2026-10-26）。
//!
//! 実行体に片付けの口を足しても、アプリが回さなければ実機では何も起きません ——
//! 試験は通り、画面だけが古いまま、という形になります。

const LIB: &str = include_str!("../src/lib.rs");

#[test]
fn the_app_starts_the_console_reaper() {
    // シェルが `exit` で終わった端末を閉じる片付け。回さないと「ログアウト」のまま残る。
    assert!(
        LIB.contains(".run_console_reaper()"),
        "**シェルが終わった端末を閉じる片付けを、アプリが回していません**"
    );
}

#[test]
fn the_app_exposes_the_standing_allowance_commands() {
    // 「外すまで許可」の口。**登録し忘れると、画面から呼んでも届きません。**
    for command in [
        "session_cmd::operation_answer_standing",
        "session_cmd::standing_list",
        "session_cmd::standing_revoke",
        "session_cmd::standing_revoke_all",
    ] {
        assert!(LIB.contains(command), "{command} が登録されていません");
    }
}

#[test]
fn the_app_exposes_the_check_commands() {
    // 点検表（D72）。**登録し忘れると、画面の［回す］が届きません。**
    for command in ["check_cmd::checks_overview", "check_cmd::check_run"] {
        assert!(LIB.contains(command), "{command} が登録されていません");
    }
}

#[test]
fn the_app_exposes_the_check_proposal_and_pushes_it_to_the_screen() {
    // AI の点検の案（D72 の次の段）。**押し出さないと人は気づかず、登録しないと保存の口が届かない。**
    for wired in [
        "check_cmd::check_proposal",
        "check_cmd::check_proposal_save",
        "check_cmd::check_proposal_dismiss",
        "check_cmd::spawn_check_proposal_bridge(",
    ] {
        assert!(LIB.contains(wired), "{wired} が繋がっていません");
    }
}

#[test]
fn the_app_exposes_the_vault_unlock_commands() {
    // パスワード管理の解錠。**登録し忘れると、画面から生体認証の窓を出せません。**
    for wired in [
        "vault_cmd::vault_biometric_available",
        "vault_cmd::vault_unlock",
        "app.manage(vault_cmd::VaultState::default())",
    ] {
        assert!(LIB.contains(wired), "{wired} が繋がっていません");
    }
}

#[test]
fn the_app_exposes_the_password_screen_commands() {
    // パスワードの面。**登録し忘れると、画面の釦が届きません**（部品の試験は偽物の実行体で通ります）。
    for wired in [
        "vault_cmd::vault_status",
        "vault_cmd::vault_lock",
        "vault_cmd::vault_touch",
        "vault_cmd::vault_screen",
        "vault_cmd::entries::vault_entries",
        "vault_cmd::entries::vault_add",
        "vault_cmd::entries::vault_update",
        "vault_cmd::entries::vault_remove",
        "vault_cmd::entries::vault_reveal",
        "vault_cmd::entries::vault_recover_dropped",
        "vault_cmd::clipboard::vault_copy_password",
        "vault_cmd::settings::vault_set_master_password",
        "vault_cmd::settings::vault_set_factor",
        "vault_cmd::settings::vault_totp_begin",
        "vault_cmd::settings::vault_totp_confirm",
    ] {
        assert!(LIB.contains(wired), "{wired} が繋がっていません");
    }
}

#[test]
fn the_app_wires_the_saved_login_question_to_the_screen_and_the_vault_to_the_engine() {
    // AI が保存したパスワードを使う口。**繋ぎ忘れると、問いが画面に出ないまま時間切れになるか、
    // 「パスワード管理が繋がれていません」と断り続けます。**
    for wired in [
        "vault_cmd::ai_use::saved_login_request",
        "vault_cmd::ai_use::saved_login_answer",
        "vault_cmd::ai_use::spawn_bridge(",
        "engine.set_saved_logins(",
    ] {
        assert!(LIB.contains(wired), "{wired} が繋がっていません");
    }
}
