//! **いくつかのサービスの「自動で立ち上がるか・いま動いているか」を 1 回で読む**
//! （2026-12-07・別の席からの報告）。**サーバーを一切使いません。**
//!
//! 再起動のあとに戻るかを、httpd・php-fpm・mariadb・memcached でまとめて確かめたかったのに、
//! `service_status` を 1 つずつ読んで、Loaded の行の enabled を目で拾っていました。

use sshboard_engine::probes::{self, ServiceState};

#[test]
fn every_name_is_quoted_so_none_can_become_a_command() {
    let command =
        probes::services_overview(&["httpd".into(), "x; rm -rf /".into()]).expect("名前はある");
    assert!(
        command.contains("'x; rm -rf /'"),
        "囲われていない: {command}"
    );
    assert!(
        command.contains("is-enabled") && command.contains("is-active"),
        "{command}"
    );
    for forbidden in [
        "restart", "start ", "stop", "enable ", "disable", "> ", ">>",
    ] {
        assert!(
            !command.contains(forbidden),
            "`{forbidden}` が入っている: {command}"
        );
    }
}

#[test]
fn an_empty_list_or_an_empty_name_is_refused() {
    assert!(probes::services_overview(&[]).is_err());
    assert!(probes::services_overview(&["httpd".into(), " ".into()]).is_err());
}

#[test]
fn too_many_names_are_refused_rather_than_cut() {
    let many: Vec<String> = (0..=probes::MAX_SERVICES)
        .map(|n| format!("u{n}"))
        .collect();
    assert!(probes::services_overview(&many).is_err());
}

#[test]
fn the_answer_comes_back_one_row_per_service() {
    let stdout =
        "httpd\tenabled\tactive\nmemcached\tdisabled\tinactive\nnope\tnot-found\tinactive\n";
    let rows = probes::parse_services_overview(stdout);
    assert_eq!(
        rows,
        vec![
            ServiceState {
                unit: "httpd".into(),
                enabled: "enabled".into(),
                active: "active".into()
            },
            ServiceState {
                unit: "memcached".into(),
                enabled: "disabled".into(),
                active: "inactive".into()
            },
            ServiceState {
                unit: "nope".into(),
                enabled: "not-found".into(),
                active: "inactive".into()
            },
        ]
    );
}
