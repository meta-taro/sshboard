//! sshboard のデスクトップアプリ。
//!
//! **GUI と MCP が同じプロセスに同居する**（decisions D8 / D15）。
//! 裏で見えないセッションを 1 本も増やさないための前提（PRD §4-1）。

mod agent_cursor;
mod allowlist_cmd;
mod attention;
mod bridge;
mod bundle_cmd;
mod call_person;
mod capture;
mod check_cmd;
mod commands;
mod connections_cmd;
mod console_grant_cmd;
mod fence_links_cmd;
mod journal_cmd;
mod mcp_host;
mod menu;
mod pending;
mod remote_cmd;
mod screen_failure;
mod screen_failure_app;
mod session_cmd;
mod stdio_listen;
mod stdio_proxy;
mod stdio_stand_in;
mod stream_host;
mod transfer_cmd;
mod transfer_queue;
mod vault_cmd;
mod version;

use std::sync::Arc;

use sshboard_band::Band;
use sshboard_connections::ConnectionsWatch;
use sshboard_engine::Engine;
use sshboard_stream::OutputStream;
use tauri::Manager;

use crate::commands::McpUrl;
use crate::pending::PendingLines;

pub fn run() {
    // **GUI を出す前に見ます**（Issue #2）。
    //
    // `--mcp-stdio-proxy` で起動されたら、窓を作らずに中継として走ります。
    // これがあると `claude mcp add sshboard -- <実行ファイル> --mcp-stdio-proxy` と
    // 書けて、**合言葉が `~/.claude.json` にもコマンド履歴にも残りません。**
    //
    // Windows の release ビルドは `windows_subsystem = "windows"` です。
    // **コンソールは付きませんが、親が繋いだ pipe は生きています** —
    // MCP クライアントは必ず stdio を pipe で渡すので、ここは動きます。
    let args: Vec<String> = std::env::args().skip(1).collect();
    if stdio_proxy::requested(&args) {
        stdio_proxy::run();
        return;
    }

    tauri::Builder::default()
        // **いちばん先に登録する**（Tauri の作法）。
        //
        // 2 つ目を起動させない（D35 / Issue #2）。理由は 2 つ:
        //
        // 1. **MCP の口は 1 つしか無い。**ポートを固定した（D33）ので、
        //    2 つ目は必ず bind に失敗する。**失敗した方の画面は MCP を持たない**
        //    まま開き、人からは「なぜか AI から見えない窓」に見える
        // 2. **「人と AI が同じ画面を見る」が前提**（PRD §4-1）。
        //    画面が 2 枚ある状態は、そもそも想定していない
        //
        // **黙って終わらない。**既にある窓を前へ出してから終わります。
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            let Some(window) = app.get_webview_window("main") else {
                return;
            };
            // **最小化されている・裏に隠れている**の両方を戻す。
            // 片方だけだと「押したのに何も起きない」に見える。
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }))
        .plugin(tauri_plugin_dialog::init())
        // 自動更新（D34）。**黙って入れ替えません。**
        // 見つけたら画面に出し、押すのは人。SSH の鍵を扱う道具が
        // 無断で自分を書き換えるのは、この製品の性格に合いません。
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // **問いが出たら OS の通知でも呼ぶ**（2026-12-07）。Rust の側からだけ使います。
        .plugin(tauri_plugin_notification::init())
        // **押しても何も起きない項目を残さない。**受け手はここ 1 か所。
        .on_menu_event(menu::handle_event)
        .invoke_handler(tauri::generate_handler![
            call_person::set_call_text,
            remote_cmd::remote_status,
            remote_cmd::remote_begin,
            remote_cmd::remote_confirm,
            remote_cmd::remote_cancel,
            remote_cmd::remote_remove,
            vault_cmd::vault_biometric_available,
            vault_cmd::vault_unlock,
            vault_cmd::vault_status,
            vault_cmd::vault_lock,
            vault_cmd::vault_touch,
            vault_cmd::vault_screen,
            vault_cmd::entries::vault_entries,
            vault_cmd::entries::vault_add,
            vault_cmd::entries::vault_update,
            vault_cmd::entries::vault_remove,
            vault_cmd::entries::vault_reveal,
            vault_cmd::entries::vault_recover_dropped,
            vault_cmd::clipboard::vault_copy_password,
            vault_cmd::settings::vault_set_master_password,
            vault_cmd::settings::vault_set_factor,
            vault_cmd::settings::vault_totp_begin,
            vault_cmd::settings::vault_totp_confirm,
            agent_cursor::agent_act_done,
            commands::app_version,
            commands::report_facts,
            commands::band_export,
            session_cmd::attention_how,
            session_cmd::attention_set,
            commands::band_ack,
            commands::mcp_url,
            commands::stream_follow,
            commands::stop_stream,
            commands::mcp_stop,
            commands::mcp_running,
            bundle_cmd::bundle_export,
            bundle_cmd::bundle_import,
            connections_cmd::connection_password_save,
            connections_cmd::connection_passphrase_save,
            connections_cmd::connection_has_passphrase,
            connections_cmd::connection_has_password,
            connections_cmd::connections_list,
            connections_cmd::ssh_config_candidates,
            allowlist_cmd::allowlist_overview,
            check_cmd::checks_overview,
            check_cmd::check_run,
            check_cmd::check_proposal,
            check_cmd::check_proposal_save,
            check_cmd::check_proposal_dismiss,
            connections_cmd::connections_path,
            connections_cmd::connection_save,
            connections_cmd::connection_delete,
            connections_cmd::connection_move,
            connections_cmd::inspect_key_file,
            session_cmd::session_connect,
            session_cmd::session_disconnect,
            session_cmd::session_status,
            session_cmd::session_focus,
            session_cmd::remote_list_dir,
            session_cmd::remote_read_file,
            session_cmd::remote_ensure_dir,
            session_cmd::remote_file_rename,
            session_cmd::remote_file_remove,
            session_cmd::remote_file_mode,
            session_cmd::remote_file_chmod,
            fence_links_cmd::remote_fence_links,
            transfer_cmd::remote_upload,
            transfer_cmd::remote_download,
            transfer_cmd::transfer_queue_list,
            transfer_cmd::transfer_cancel,
            transfer_cmd::transfer_cancel_all,
            transfer_cmd::transfer_clear_finished,
            session_cmd::local_list_dir,
            session_cmd::console_open,
            session_cmd::console_type,
            session_cmd::console_resize,
            session_cmd::console_take,
            session_cmd::console_give,
            session_cmd::console_stop,
            session_cmd::console_holder,
            session_cmd::console_list,
            session_cmd::console_on_screen,
            session_cmd::console_open_another,
            session_cmd::console_type_into,
            session_cmd::console_stop_of,
            session_cmd::console_take_of,
            session_cmd::console_resize_of,
            session_cmd::console_request,
            session_cmd::operation_request,
            session_cmd::operation_proposal,
            session_cmd::transfers_recent,
            session_cmd::operation_register,
            session_cmd::operation_dismiss,
            session_cmd::operation_answer,
            session_cmd::operation_answer_standing,
            session_cmd::standing_list,
            session_cmd::standing_revoke,
            session_cmd::standing_revoke_all,
            console_grant_cmd::console_grant,
            console_grant_cmd::console_grant_revoke,
            console_grant_cmd::console_grant_state,
            session_cmd::passphrase_request,
            session_cmd::passphrase_dismiss,
            // **ホスト鍵の問いに、人が答える口**（Issue #26）。
            // 無いまま出していたので、**AI からは待ちが見えるのに
            // 人の画面から答えられない**状態でした。
            session_cmd::host_key_request,
            session_cmd::host_key_trust,
            session_cmd::host_key_refuse,
            session_cmd::console_answer,
            session_cmd::diagnostics_recent,
            journal_cmd::journal_days,
            journal_cmd::journal_read,
            vault_cmd::ai_use::saved_login_request,
            vault_cmd::ai_use::saved_login_answer,
            menu::set_menu_labels
        ])
        .setup(|app| {
            let band = Band::new();

            // **購読は MCP を立てる前に済ませる。**
            // 逆にすると、画面が繋がる前に来た呼び出しが帯へ出ないまま通ってしまう。
            let subscriber = band.subscribe();

            // **帯の控え**（Phase 2「監査ログの永続化」）。画面と同じく、
            // MCP を立てる前に購読する。後にすると、最初の呼び出しが控えに残らない。
            // 置き場所が分からないときは、**仮の場所に書かず、控えだけを諦める。**
            match journal_cmd::default_dir() {
                Some(dir) => {
                    let journal = sshboard_band::Journal::new(dir, journal_cmd::KEEP_DAYS);
                    journal_cmd::spawn_writer(journal.clone(), band.subscribe());
                    app.manage(journal);
                }
                None => eprintln!("[sshboard] 帯の控えの置き場所が分かりません"),
            }

            // 接続一覧が変わったことを配る口。**人と AI の両方が書き換える**ので、
            // 画面へ押し出さないと、AI が足した接続を人が知らないままになる（PRD §4-2）。
            let connections_watch = Arc::new(ConnectionsWatch::new());
            app.manage(Arc::clone(&connections_watch));
            connections_cmd::spawn_bridge(app.handle().clone(), Arc::clone(&connections_watch));

            // 接続一覧の置き場所。**OS の既定の場所**（Windows / macOS で別）。
            let connections_path = match sshboard_connections::default_path() {
                Ok(path) => {
                    app.manage(connections_cmd::ConnectionsPath(path.clone()));
                    Some(path)
                }
                // 置き場所が分からないなら、接続管理だけが使えない。
                // **アプリ全体を止めない。**
                Err(error) => {
                    eprintln!("[sshboard] 接続一覧の置き場所が分かりません: {error}");
                    None
                }
            };

            // **外から書き換えられた一覧も拾う。**上の口が鳴るのは「この中で
            // 書き換えたとき」だけで、人がエディタで直した場合は鳴らなかった（D59）。
            if let Some(path) = connections_path.clone() {
                tauri::async_runtime::spawn(sshboard_connections::look_for_external_changes(
                    path,
                    Arc::clone(&connections_watch),
                ));
            }

            app.manage(PendingLines::new());
            // **エージェント専用カーソル**（2026-11-12）。画面の答えを番号で待つ口。
            app.manage(agent_cursor::AgentCursor::new(app.handle().clone()));
            app.manage(McpUrl::default());
            app.manage(band.clone());

            // 追尾している出力。**GUI と MCP で同じ 1 本を共有する**（PRD §4-1）。
            let stream = Arc::new(OutputStream::new());
            app.manage(Arc::clone(&stream));

            bridge::spawn(app.handle().clone(), subscriber);
            stream_host::spawn_bridge(app.handle().clone(), Arc::clone(&stream));

            // **すべての操作が通る 1 か所**（PRD §4-1）。
            // GUI も MCP もここを共有する。ここを迂回した経路を作った瞬間に
            // 「裏で見えない SSH」が生まれる。
            let engine = Arc::new(Engine::with_diagnostics(
                band.clone(),
                Arc::clone(&stream),
                // 置き場所が分からないときは、存在しないパスを渡して
                // **「登録されていません」と正直に断らせる。**繋げてしまうよりよい。
                connections_path.unwrap_or_else(|| std::path::PathBuf::from("connections.toml")),
                sshboard_diag::Diagnostics::new(),
            ));
            app.manage(Arc::clone(&engine));
            // 人の画面の転送の列。接続ごとに 1 件ずつ動かします。
            app.manage(transfer_cmd::TransferQueue::new(Arc::clone(&engine)));
            // **出先の許可の種**（2026-12-04）。登録してあれば、起動したときから使えます。
            // 用途ごとに別の種です（走らせる許可・新しい操作の登録）。
            app.manage(remote_cmd::PendingRemoteKey::default());
            // パスワード管理の入れ物。解錠の状態は、この中（メモリ）にだけあります。
            app.manage(vault_cmd::VaultState::default());
            // **AI が保存したパスワードを使う口へ、同じ入れ物を渡す。**AI は中身を読みません ——
            // 実行体が、人が画面で確かめたあとに、AI の握る端末へ直接打ちます。
            engine.set_saved_logins(Arc::new(sshboard_engine::VaultLogins(
                app.state::<vault_cmd::VaultState>().shared(),
            )));
            vault_cmd::ai_use::spawn_bridge(app.handle().clone(), Arc::clone(&engine));
            {
                let engine = Arc::clone(&engine);
                tauri::async_runtime::spawn(
                    async move { remote_cmd::restore_saved(&engine).await },
                );
            }
            session_cmd::spawn_bridge(app.handle().clone(), Arc::clone(&engine));
            // **接続ごとの出力を画面へ**（D60）。繋ぎ忘れると、
            // その接続の端末だけが無言になります（Issue #10 の形）。
            stream_host::spawn_connection_bridges(app.handle().clone(), Arc::clone(&engine));
            // **端末ごとの出力を画面へ**（分割）。繋ぎ忘れると、
            // 2 枚目の面だけが無言になります（Issue #10 の形）。
            stream_host::spawn_console_bridges(app.handle().clone(), Arc::clone(&engine));
            // **AI が握った瞬間に、人の側の入力が締まる**必要がある（D29）。
            session_cmd::spawn_console_bridge(app.handle().clone(), Arc::clone(&engine));
            // **何枚描けばよいかを画面へ**（分割）。押し出さないと、
            // 2 枚目を開いても画面は 1 枚のままです。
            session_cmd::spawn_consoles_bridge(app.handle().clone(), Arc::clone(&engine));
            // **シェルが終わった端末を閉じる**（2026-10-26）。`exit` でログアウトしても
            // 終わった端末が画面に残っていた。閉じれば上の橋が画面へ押し出します。
            {
                let engine = Arc::clone(&engine);
                tauri::async_runtime::spawn(async move { engine.run_console_reaper().await });
            }
            // **AI からの頼みを画面へ**（D42）。出せない問いは無いのと同じ。
            session_cmd::spawn_console_request_bridge(app.handle().clone(), Arc::clone(&engine));
            // **出せない画面を案内しない**（Issue #13）。
            session_cmd::spawn_passphrase_bridge(app.handle().clone(), Arc::clone(&engine));
            session_cmd::spawn_host_key_bridge(app.handle().clone(), Arc::clone(&engine));
            // **走らせてよいかを人へ問う**（D45 / D47）。
            session_cmd::spawn_operation_bridge(app.handle().clone(), Arc::clone(&engine));
            session_cmd::spawn_proposal_bridge(app.handle().clone(), Arc::clone(&engine));
            check_cmd::spawn_check_proposal_bridge(app.handle().clone(), Arc::clone(&engine));
            session_cmd::spawn_transfer_bridge(app.handle().clone(), Arc::clone(&engine));

            mcp_host::spawn(
                app.handle().clone(),
                band,
                stream,
                connections_watch,
                engine,
            );

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tauri アプリを起動できません");
}
