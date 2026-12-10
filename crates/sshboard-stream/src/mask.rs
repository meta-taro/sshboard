//! **打ち込んだ秘密を、出力から伏せる。**
//!
//! 保存したパスワードを端末へ打つと、相手が打った字を返してくることがあります（エコー）。
//! 出力は AI が読める所にも、画面にも出るので、**流す前・溜める前に決まった印へ置き換えます。**
//!
//! # 2 つの段
//!
//! - **溜めた分**（あとから読む所・画面の描き直し）は、足すたびに末尾を見直します。
//!   塊の境目で割れて届いても、つながった所で置き換わります。出力は 1 バイトも止めません。
//! - **いま流す分**は、流したあとで取り消せません。秘密の頭と同じ字で終わる塊は、
//!   続きが届くまで末尾を手元に止めます。**止めるのは、打った直後の短い間だけ**です。
//!
//! # なぜ、止めるのを直後だけにするか
//!
//! 止め続けると、「どの字を打つと出力が止まるか」を見るだけで、頭の字から順に当てられます。
//! 打った字が返ってくるのは打った直後なので、そこだけ止め、1 回伏せ終えたらやめます。
//! そのあと割れて届いた分は、流れる所には出ることがありますが、溜めた分には残りません。
//!
//! # これは壁ではありません
//!
//! 端末を握っている側は、相手の機械に字を**変えた形で**出させることができます
//! （逆さに並べる・1 字ずつ空白を挟む）。そこまでは、置き換えでは止められません。
//! 止めているのは、打つ前に人が画面で確かめることです。

use std::time::{Duration, Instant};

/// 秘密の代わりに出す印。**どの秘密でも同じ**（長さを教えない）。
pub const MASK: &str = "********";

/// これより短い秘密は伏せません（バイト数）。
///
/// 1〜3 バイトを伏せると、ふつうの出力のあちこちが印に変わり、
/// **どの字が印に変わったかから、秘密そのものが読めます。**
pub const MIN_MASKED_BYTES: usize = 4;

/// 打った直後、返ってくる字を待って末尾を止める長さ。
pub const ECHO_WINDOW: Duration = Duration::from_secs(3);

/// 1 本の出力で覚える秘密の数。超えたら古い方から忘れます。
const MAX_SECRETS: usize = 8;

/// 1 本の出力が覚えている秘密と、流す前に止めている末尾。
#[derive(Default)]
pub(crate) struct Masks {
    /// 長い順（短い方が長い方の一部でも、長い方を先に置き換える）。
    secrets: Vec<Vec<u8>>,
    /// 秘密の頭かもしれないので、まだ流していない末尾。
    held: Vec<u8>,
    /// この時刻まで、末尾を止める。
    echo_until: Option<Instant>,
}

impl Masks {
    /// 秘密を 1 つ覚える。短すぎるものは覚えません（[`MIN_MASKED_BYTES`]）。
    pub(crate) fn remember(&mut self, secret: &[u8], echo_window: Duration, now: Instant) {
        if secret.len() < MIN_MASKED_BYTES {
            return;
        }
        if !self.secrets.iter().any(|held| held == secret) {
            if self.secrets.len() >= MAX_SECRETS {
                self.secrets.remove(0);
            }
            self.secrets.push(secret.to_vec());
            self.secrets
                .sort_by_key(|held| std::cmp::Reverse(held.len()));
        }
        self.echo_until = (!echo_window.is_zero()).then(|| now + echo_window);
    }

    /// **覚えた秘密を全部忘れる**（端末を閉じた・人が AI を止めた）。控えは、捨てる前に 0 で埋めます。
    ///
    /// 流さずに止めていた末尾を返します（呼んだ側が流します。出力を失わないため）。
    pub(crate) fn forget(&mut self) -> Vec<u8> {
        for secret in &mut self.secrets {
            secret.fill(0);
        }
        self.secrets.clear();
        self.echo_until = None;
        std::mem::take(&mut self.held)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// **いま流してよい分**を返す。秘密は印に変わり、秘密の頭かもしれない末尾は止まります。
    pub(crate) fn live(&mut self, chunk: &[u8], now: Instant) -> Vec<u8> {
        let mut joined = std::mem::take(&mut self.held);
        joined.extend_from_slice(chunk);
        let (mut out, found) = replaced(&joined, &self.secrets);
        if found || self.echo_until.is_some_and(|until| now >= until) {
            // **1 回伏せ終えたか、窓が過ぎた。**以後は止めません。
            self.echo_until = None;
        }
        if self.echo_until.is_some() {
            let keep = self.possible_head(&out);
            self.held = out.split_off(out.len() - keep);
        }
        out
    }

    /// 素のテキストの 1 塊の中の秘密を、印に変える。
    pub(crate) fn text(&self, text: String) -> String {
        let (out, found) = replaced(text.as_bytes(), &self.secrets);
        if found {
            lossless(out)
        } else {
            text
        }
    }

    /// **溜めた生の出力の末尾**（いま足した `appended` バイトと、その手前）を見直す。
    pub(crate) fn settle_bytes(&self, tail: &mut Vec<u8>, appended: usize) {
        let from = tail.len().saturating_sub(appended + self.reach());
        let (out, found) = replaced(&tail[from..], &self.secrets);
        if found {
            tail.truncate(from);
            tail.extend_from_slice(&out);
        }
    }

    /// **溜めた素のテキストの末尾**を見直す。
    pub(crate) fn settle_text(&self, tail: &mut String, appended: usize) {
        let mut from = tail.len().saturating_sub(appended + self.reach());
        while !tail.is_char_boundary(from) {
            from -= 1;
        }
        let (out, found) = replaced(&tail.as_bytes()[from..], &self.secrets);
        if found {
            tail.truncate(from);
            tail.push_str(&lossless(out));
        }
    }

    /// 境目をまたいだ秘密を見つけるのに、足した分の手前をどこまで見るか。
    fn reach(&self) -> usize {
        self.secrets
            .first()
            .map_or(0, |longest| longest.len().saturating_sub(1))
    }

    /// `out` の末尾のうち、どれかの秘密の頭と同じ並びの、いちばん長い長さ。
    fn possible_head(&self, out: &[u8]) -> usize {
        self.secrets
            .iter()
            .map(|secret| {
                let longest = secret.len().saturating_sub(1).min(out.len());
                (1..=longest)
                    .rev()
                    .find(|keep| out.ends_with(&secret[..*keep]))
                    .unwrap_or(0)
            })
            .max()
            .unwrap_or(0)
    }
}

/// 秘密は正しい UTF-8 で、印は ASCII なので、正しい UTF-8 の中で置き換えても崩れません。
/// 崩れていたら（来ないはずですが）、読めない字に置き換えて落としません。
fn lossless(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|broken| String::from_utf8_lossy(broken.as_bytes()).into_owned())
}

impl Drop for Masks {
    fn drop(&mut self) {
        // 出力ごと捨てられるときも、控えを 0 で埋めてから。
        self.forget();
    }
}

/// `bytes` の中の秘密を全部、印に変えたもの。1 つでも変えたら true。
fn replaced(bytes: &[u8], secrets: &[Vec<u8>]) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(bytes.len());
    let mut found = false;
    let mut at = 0;
    while at < bytes.len() {
        match secrets
            .iter()
            .find(|secret| bytes[at..].starts_with(secret))
        {
            Some(secret) => {
                out.extend_from_slice(MASK.as_bytes());
                at += secret.len();
                found = true;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    (out, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masks(secret: &str) -> Masks {
        let mut masks = Masks::default();
        masks.remember(secret.as_bytes(), ECHO_WINDOW, Instant::now());
        masks
    }

    #[test]
    fn a_secret_too_short_to_mask_safely_is_not_remembered() {
        let masks = masks("abc");

        assert!(masks.is_empty(), "3 バイトの秘密を覚えた");
    }

    #[test]
    fn the_longer_secret_wins_where_two_overlap() {
        let mut masks = masks("fake");
        masks.remember(b"fake-longer", ECHO_WINDOW, Instant::now());

        let out = masks.live(b"[fake-longer]", Instant::now());

        assert_eq!(out, format!("[{MASK}]").into_bytes());
    }

    #[test]
    fn the_oldest_secret_is_forgotten_past_the_limit() {
        let mut masks = Masks::default();
        for n in 0..=MAX_SECRETS {
            masks.remember(format!("fake-{n}").as_bytes(), ECHO_WINDOW, Instant::now());
        }

        assert_eq!(masks.secrets.len(), MAX_SECRETS);
    }

    #[test]
    fn the_window_closes_by_the_clock() {
        let start = Instant::now();
        let mut masks = Masks::default();
        masks.remember(b"fake-secret", ECHO_WINDOW, start);

        let held = masks.live(b"fa", start);
        let later = masks.live(b"x", start + ECHO_WINDOW);

        assert!(held.is_empty(), "窓の中なのに、頭を流した");
        assert_eq!(later, b"fax".to_vec(), "窓が過ぎたのに、止めた分を流さない");
    }
}
