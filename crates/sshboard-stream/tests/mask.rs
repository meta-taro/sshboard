//! **打ち込んだ秘密を、出力から伏せる。**
//!
//! 保存したパスワードを AI の握る端末へ打つとき、相手が打った字を返してくる（エコー）と、
//! その字が出力に混ざります。出力は AI が読める所（`read_console`）にも、画面にも、
//! 画面の撮影にも出るので、**流す前・溜める前に決まった印へ置き換えます。**
//!
//! 見張るのは、
//!
//! 1. 1 つの塊に丸ごと入っていれば、生にも素にも出ない
//! 2. **塊の境目で割れていても**出ない（2 つに・1 バイトずつに）
//! 3. 直後の窓が過ぎたあとに割れて届いても、**溜めた分（あとから読む所）には残らない**
//! 4. 印は長さを教えない（どの秘密でも同じ印）
//! 5. 秘密を覚えさせていない出力は、1 バイトも変わらない
//! 6. 伏せたあとも、前後の出力は欠けない
//!
//! **出てくる値は、見て分かる偽物です。**

use std::time::Duration;

use sshboard_stream::{OutputStream, MASK};

const FAKE: &str = "not-a-real-secret-1";

fn raw_text(stream: &OutputStream) -> String {
    String::from_utf8_lossy(&stream.raw_tail()).into_owned()
}

#[test]
fn a_secret_inside_one_chunk_never_reaches_either_side() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    let mut plain = stream.subscribe_plain();
    stream.mask(FAKE);

    stream
        .push(format!("Password: {FAKE}\r\nok\r\n").as_bytes())
        .unwrap();

    let live_raw = String::from_utf8(raw.try_recv().unwrap()).unwrap();
    let live_plain = plain.try_recv().unwrap();
    for seen in [live_raw, live_plain, stream.plain_tail(), raw_text(&stream)] {
        assert!(!seen.contains(FAKE), "秘密が出た: {seen}");
        assert!(seen.contains(MASK), "印が無い: {seen}");
        assert!(seen.contains("Password: "), "前の出力が欠けた: {seen}");
        assert!(seen.contains("ok"), "後ろの出力が欠けた: {seen}");
    }
}

#[test]
fn a_secret_split_across_two_chunks_is_still_masked_everywhere() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    let mut plain = stream.subscribe_plain();
    stream.mask(FAKE);
    let (head, tail) = FAKE.split_at(7);

    stream.push(format!("$ {head}").as_bytes()).unwrap();
    stream
        .push(format!("{tail}\r\ndone\r\n").as_bytes())
        .unwrap();

    let mut live_raw = String::new();
    while let Ok(chunk) = raw.try_recv() {
        live_raw.push_str(&String::from_utf8_lossy(&chunk));
    }
    let mut live_plain = String::new();
    while let Ok(text) = plain.try_recv() {
        live_plain.push_str(&text);
    }
    for seen in [live_raw, live_plain, stream.plain_tail(), raw_text(&stream)] {
        assert!(!seen.contains(FAKE), "秘密が出た: {seen}");
        assert!(!seen.contains(head), "割れた前半が出た: {seen}");
        assert!(!seen.contains(tail), "割れた後半が出た: {seen}");
        assert_eq!(seen.matches(MASK).count(), 1, "印が 1 つではない: {seen}");
        assert!(seen.starts_with("$ "), "前の出力が欠けた: {seen}");
        assert!(seen.contains("done"), "後ろの出力が欠けた: {seen}");
    }
}

#[test]
fn a_secret_echoed_one_byte_at_a_time_is_still_masked() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    stream.mask(FAKE);

    stream.push(b"> ").unwrap();
    for byte in FAKE.as_bytes() {
        stream.push(&[*byte]).unwrap();
    }
    stream.push(b"\r\n").unwrap();

    let mut live_raw = String::new();
    while let Ok(chunk) = raw.try_recv() {
        live_raw.push_str(&String::from_utf8_lossy(&chunk));
    }
    for seen in [live_raw, stream.plain_tail(), raw_text(&stream)] {
        assert!(!seen.contains(FAKE), "秘密が出た: {seen}");
        assert!(
            !seen.contains(&FAKE[..6]),
            "秘密の頭が、印の前に出ている: {seen}"
        );
        assert_eq!(seen.matches(MASK).count(), 1, "{seen}");
    }
}

#[test]
fn held_back_bytes_that_turn_out_not_to_be_the_secret_are_not_lost() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    stream.mask(FAKE);

    // 秘密の頭と同じ字で終わる出力（そのあと、別の字が続く）。
    stream.push(b"value: not-a-re").unwrap();
    stream.push(b"lated thing\r\n").unwrap();

    let mut live_raw = String::new();
    while let Ok(chunk) = raw.try_recv() {
        live_raw.push_str(&String::from_utf8_lossy(&chunk));
    }
    assert_eq!(live_raw, "value: not-a-related thing\r\n");
    assert_eq!(raw_text(&stream), "value: not-a-related thing\r\n");
    assert!(!stream.plain_tail().contains(MASK));
}

#[test]
fn after_the_echo_window_a_split_secret_is_still_gone_from_what_is_read_later() {
    let stream = OutputStream::new();
    // **直後の窓を 0 にする**（窓が過ぎたあとの出力を作る）。
    stream.mask_for(FAKE, Duration::ZERO);
    let (head, tail) = FAKE.split_at(5);

    stream.push(format!("history: {head}").as_bytes()).unwrap();
    stream.push(format!("{tail} end\r\n").as_bytes()).unwrap();

    for seen in [stream.plain_tail(), raw_text(&stream)] {
        assert!(!seen.contains(FAKE), "溜めた分に秘密が残った: {seen}");
        assert!(seen.contains(MASK), "{seen}");
        assert!(seen.contains("history: "), "{seen}");
        assert!(seen.contains(" end"), "{seen}");
    }
}

#[test]
fn after_the_echo_window_nothing_is_held_back() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    stream.mask_for(FAKE, Duration::ZERO);

    // 秘密の頭と同じ 1 字。**窓が過ぎたあとは、止めずにすぐ流す**
    // （止めると、人が打った字が次の出力まで画面に出ない）。
    stream.push(b"n").unwrap();

    assert_eq!(raw.try_recv().unwrap(), b"n".to_vec());
}

#[test]
fn once_the_echo_was_masked_nothing_more_is_held_back() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    stream.mask(FAKE);
    stream.push(format!("{FAKE}\r\n").as_bytes()).unwrap();
    let _ = raw.try_recv();

    // **伏せ終わったあとは、頭が同じ字でも止めない。**
    // 止め続けると、「どの字で止まるか」から頭の字を当てられます。
    stream.push(b"n").unwrap();

    assert_eq!(raw.try_recv().unwrap(), b"n".to_vec());
}

#[test]
fn the_mask_is_the_same_whatever_the_length_of_the_secret() {
    let short = OutputStream::new();
    short.mask("fake");
    short.push(b"[fake]").unwrap();
    let long = OutputStream::new();
    long.mask("fake-fake-fake-fake-fake-fake-fake");
    long.push(b"[fake-fake-fake-fake-fake-fake-fake]").unwrap();

    assert_eq!(short.plain_tail(), format!("[{MASK}]"));
    assert_eq!(long.plain_tail(), short.plain_tail(), "印から長さが読める");
}

#[test]
fn a_secret_broken_up_by_colour_codes_is_masked_in_the_text_the_ai_reads() {
    let stream = OutputStream::new();
    stream.mask(FAKE);
    let (head, tail) = FAKE.split_at(4);

    // 行の編集が色を挟んだ形（生では続いていないが、素では続く）。
    stream
        .push(format!("\x1b[32m{head}\x1b[0m{tail}\r\n").as_bytes())
        .unwrap();

    let seen = stream.plain_tail();
    assert!(!seen.contains(FAKE), "素の側に秘密が出た: {seen}");
    assert!(seen.contains(MASK), "{seen}");
}

#[test]
fn a_stream_that_was_told_no_secret_passes_every_byte_through() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();

    stream.push(format!("{FAKE}\r\n").as_bytes()).unwrap();

    assert_eq!(raw.try_recv().unwrap(), format!("{FAKE}\r\n").into_bytes());
    assert!(stream.plain_tail().contains(FAKE));
}

#[test]
fn a_multibyte_secret_is_masked_without_breaking_the_text_around_it() {
    let stream = OutputStream::new();
    stream.mask("にせもの合言葉");

    stream.push("前 にせもの".as_bytes()).unwrap();
    stream.push("合言葉 後\r\n".as_bytes()).unwrap();

    assert_eq!(stream.plain_tail(), format!("前 {MASK} 後\n"));
}

#[test]
fn forgetting_the_secrets_lets_held_bytes_through_and_stops_masking() {
    let stream = OutputStream::new();
    let mut raw = stream.subscribe_raw();
    stream.mask(FAKE);
    // 秘密の頭と同じ字で終わる出力（末尾が止まっている）。
    stream.push(b"value: not-a-re").unwrap();
    let before: Vec<u8> = std::iter::from_fn(|| raw.try_recv().ok())
        .flatten()
        .collect();

    stream.forget_masks();
    stream.push(b"!\r\n").unwrap();

    assert_eq!(before, b"value: ".to_vec());
    let after: Vec<u8> = std::iter::from_fn(|| raw.try_recv().ok())
        .flatten()
        .collect();
    assert_eq!(
        after,
        b"not-a-re!\r\n".to_vec(),
        "忘れたときに、止めていた分を失った"
    );
    // **すでに伏せた分は、伏せたまま**（忘れても、溜めた分へ字は戻らない）。
    let masked = OutputStream::new();
    masked.mask(FAKE);
    masked.push(format!("[{FAKE}]").as_bytes()).unwrap();
    masked.forget_masks();
    assert_eq!(masked.plain_tail(), format!("[{MASK}]"));
}
