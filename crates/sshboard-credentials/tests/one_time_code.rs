//! **出先の許可に使う 6 桁**（2026-12-04・オーナーの決定）。
//!
//! スマホの認証アプリ（Google Authenticator など）が出す、30 秒ごとに変わる 6 桁です。
//! 机の前で一度だけ種を登録し、出先では人がその 6 桁を会話へ打ち返します。
//! **エージェントは種を持たないので、自分では 6 桁を作れません。**
//!
//! 見張るのは 4 つ。
//!
//! 1. **世間の認証アプリと同じ数字になる**（RFC 6238 の試験値）
//! 2. **1 度使った数字は、もう通らない**（会話に残った 6 桁を使い回させない）
//! 3. **古い数字は通らない**（前後 30 秒のずれだけ許す）
//! 4. 種を写す形（otpauth://）が、認証アプリの読める形になっている

use sshboard_credentials::{OneTimeKey, Verdict};

/// RFC 6238 付録 B の種（SHA-1）。
const RFC_SEED: &[u8] = b"12345678901234567890";

#[test]
fn the_numbers_match_the_published_test_values() {
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());

    // RFC 6238 付録 B（8 桁）の下 6 桁。
    assert_eq!(key.code_at(59), "287082");
    assert_eq!(key.code_at(1_111_111_109), "081804");
    assert_eq!(key.code_at(1_234_567_890), "005924");
    assert_eq!(key.code_at(2_000_000_000), "279037");
}

#[test]
fn the_current_number_is_accepted_once() {
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    let now = 1_234_567_890;

    let first = key.check("005924", now, None);
    let Verdict::Accepted { step } = first else {
        panic!("いまの数字が通らない: {first:?}");
    };

    // **同じ数字を、もう一度は通さない。**
    assert_eq!(key.check("005924", now, Some(step)), Verdict::AlreadyUsed);
}

#[test]
fn thirty_seconds_of_drift_is_forgiven_but_not_more() {
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    let now = 1_234_567_890;
    let previous = key.code_at(now - 30);
    let older = key.code_at(now - 90);

    assert!(matches!(
        key.check(&previous, now, None),
        Verdict::Accepted { .. }
    ));
    assert_eq!(key.check(&older, now, None), Verdict::Wrong);
}

#[test]
fn an_older_number_after_a_newer_one_is_refused() {
    // 新しい数字を使ったあとで、その前の数字を通すと「使い回し」と区別が付かない。
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    let now = 1_234_567_890;
    let Verdict::Accepted { step } = key.check(&key.code_at(now), now, None) else {
        panic!("いまの数字が通らない");
    };

    assert_eq!(
        key.check(&key.code_at(now - 30), now, Some(step)),
        Verdict::AlreadyUsed
    );
}

#[test]
fn anything_that_is_not_six_digits_is_wrong() {
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    for typed in ["", "12345", "1234567", "abcdef", "00592４"] {
        assert_eq!(
            key.check(typed, 1_234_567_890, None),
            Verdict::Wrong,
            "{typed:?}"
        );
    }
}

#[test]
fn spaces_people_type_in_the_middle_are_ignored() {
    // 認証アプリは「005 924」と区切って見せる。そのまま打たれても通す。
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    assert!(matches!(
        key.check("005 924", 1_234_567_890, None),
        Verdict::Accepted { .. }
    ));
}

#[test]
fn the_seed_travels_as_an_otpauth_link_the_apps_can_read() {
    let key = OneTimeKey::from_bytes(RFC_SEED.to_vec());
    let link = key.otpauth_uri("sshboard");

    assert!(link.starts_with("otpauth://totp/sshboard?"), "{link}");
    // RFC_SEED の base32（= なし）。
    assert!(
        link.contains("secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"),
        "{link}"
    );
    assert!(
        link.contains("digits=6") && link.contains("period=30"),
        "{link}"
    );
    // **ホスト名もユーザー名も載せない**（接続先を成果物へ書かない）。
    assert!(!link.contains('@'), "{link}");
}

#[test]
fn a_fresh_key_is_random_and_round_trips_through_its_text_form() {
    let one = OneTimeKey::generate();
    let two = OneTimeKey::generate();
    assert_ne!(one.to_text(), two.to_text(), "毎回同じ種が出ている");

    let back = OneTimeKey::from_text(&one.to_text()).expect("書いた形を読めない");
    assert_eq!(back.code_at(1_000_000), one.code_at(1_000_000));
    assert!(OneTimeKey::from_text("not base32 !!").is_none());
}

/// **提案の中身の指紋**（2026-12-06）。出先で全文を読んだ人が、6 桁と一緒に打ち返すもの。
///
/// 種で鍵をかけるので、**種を持たないエージェントは、同じ指紋の別の中身を作れません。**
#[test]
fn the_fingerprint_is_four_letters_that_follow_the_contents() {
    let key = OneTimeKey::from_bytes(b"12345678901234567890".to_vec());
    let one = key.fingerprint("run = \"crontab -l\"");
    assert_eq!(one.len(), 4, "4 文字でない: {one}");
    assert!(
        one.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
        "打ちにくい文字が入っている: {one}"
    );
    assert_eq!(
        one,
        key.fingerprint("run = \"crontab -l\""),
        "同じ中身で変わった"
    );
    assert_ne!(
        one,
        key.fingerprint("run = \"crontab -r\""),
        "中身が違うのに同じ"
    );
}

#[test]
fn another_seed_gives_another_fingerprint() {
    let mine = OneTimeKey::from_bytes(b"12345678901234567890".to_vec());
    let other = OneTimeKey::from_bytes(b"09876543210987654321".to_vec());
    assert_ne!(mine.fingerprint("same"), other.fingerprint("same"));
}

#[test]
fn a_typed_fingerprint_matches_regardless_of_case_and_spaces() {
    let key = OneTimeKey::from_bytes(b"12345678901234567890".to_vec());
    let shown = key.fingerprint("x");
    let typed = format!(" {} ", shown.to_lowercase());
    assert!(key.fingerprint_matches("x", &typed));
    assert!(!key.fingerprint_matches("y", &typed));
}
