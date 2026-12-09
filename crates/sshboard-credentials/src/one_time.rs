//! **出先の許可に使う 6 桁**（TOTP・RFC 6238）。
//!
//! スマホの認証アプリが出す、30 秒ごとに変わる 6 桁と同じものを計算します。
//! 種は机の前で一度だけ認証アプリへ写し、**置き場所は OS の資格情報ストア**です
//! （この製品は秘密を自前で持ちません）。
//!
//! **エージェントは種を持ちません。**だから会話に 6 桁を出すことはできても、
//! 自分で作ることはできません。打ち返された 6 桁が合うことが、
//! 「認証アプリを持っている人が、いま答えた」の証明になります。

use hmac::{Hmac, Mac};
use sha1::Sha1;

/// 数字が変わる間隔（秒）。認証アプリの既定と同じ。
const PERIOD: u64 = 30;
/// 桁数。認証アプリの既定と同じ。
const DIGITS: usize = 6;
/// 前後に許すずれ（区切りの数）。**時計が 30 秒ずれていても通す、まで。**
const DRIFT: u64 = 1;
/// 新しく作る種の長さ（バイト）。RFC 4226 の推奨（160 ビット）。
const SEED_BYTES: usize = 20;

/// 6 桁の種。**中身は表示しません**（`Debug` も伏せます）。
#[derive(Clone)]
pub struct OneTimeKey {
    seed: Vec<u8>,
}

impl std::fmt::Debug for OneTimeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OneTimeKey(**伏せています**)")
    }
}

/// 打たれた 6 桁を見た結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 通った。`step` は使った区切り —— **次からは、これ以前の数字を通しません。**
    Accepted { step: u64 },
    /// 合ってはいるが、もう使った（またはそれより古い）数字。
    AlreadyUsed,
    /// 合わない。
    Wrong,
}

impl OneTimeKey {
    pub fn from_bytes(seed: Vec<u8>) -> Self {
        Self { seed }
    }

    /// 新しい種を作る。**OS の乱数から取ります。**
    ///
    /// # Panics
    ///
    /// OS が乱数を返さないとき（起きれば、種を作ってよい状態ではありません）。
    pub fn generate() -> Self {
        let mut seed = vec![0u8; SEED_BYTES];
        getrandom::getrandom(&mut seed).expect("OS の乱数が取れません");
        Self { seed }
    }

    /// 保存する形（base32・`=` なし）。認証アプリに手で打ち込むときもこの形です。
    pub fn to_text(&self) -> String {
        data_encoding::BASE32_NOPAD.encode(&self.seed)
    }

    /// 保存した形から戻す。壊れていれば `None`。
    pub fn from_text(text: &str) -> Option<Self> {
        let cleaned: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        let seed = data_encoding::BASE32_NOPAD
            .decode(cleaned.as_bytes())
            .ok()?;
        (!seed.is_empty()).then_some(Self { seed })
    }

    /// 認証アプリが読む形（QR にする中身）。**接続先は 1 文字も載せません。**
    pub fn otpauth_uri(&self, label: &str) -> String {
        format!(
            "otpauth://totp/{label}?secret={}&issuer={label}&algorithm=SHA1&digits={DIGITS}&period={PERIOD}",
            self.to_text()
        )
    }

    /// ある時刻（UNIX 秒）の 6 桁。
    pub fn code_at(&self, unix_secs: u64) -> String {
        self.code_for_step(unix_secs / PERIOD)
    }

    fn code_for_step(&self, step: u64) -> String {
        let mut mac =
            Hmac::<Sha1>::new_from_slice(&self.seed).expect("HMAC はどんな長さの鍵も受けます");
        mac.update(&step.to_be_bytes());
        let digest = mac.finalize().into_bytes();
        // RFC 4226 §5.3 の切り出し。
        let offset = usize::from(digest[digest.len() - 1] & 0x0f);
        let binary = u32::from_be_bytes([
            digest[offset] & 0x7f,
            digest[offset + 1],
            digest[offset + 2],
            digest[offset + 3],
        ]);
        format!(
            "{:0width$}",
            binary % 10u32.pow(DIGITS as u32),
            width = DIGITS
        )
    }

    /// 打たれた数字を見る。`last_used` は前に通した区切り（無ければ `None`）。
    ///
    /// **新しいものから順に見ます。**同じ数字が 2 つの区切りで出ることがあり、
    /// 古い方で当てると「使い回し」と取り違えるためです。
    pub fn check(&self, typed: &str, unix_secs: u64, last_used: Option<u64>) -> Verdict {
        let digits: String = typed.chars().filter(|c| *c != ' ').collect();
        if digits.len() != DIGITS || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Verdict::Wrong;
        }
        let now = unix_secs / PERIOD;
        let newest = now + DRIFT;
        let oldest = now.saturating_sub(DRIFT);
        let matched = (oldest..=newest)
            .rev()
            .find(|step| same(&self.code_for_step(*step), &digits));
        match matched {
            None => Verdict::Wrong,
            Some(step) if last_used.is_some_and(|used| step <= used) => Verdict::AlreadyUsed,
            Some(step) => Verdict::Accepted { step },
        }
    }

    /// **中身の指紋（4 文字）**（2026-12-06）。出先で読んだ提案が、あとで差し替わったことに気づくためのもの。
    ///
    /// 種で鍵をかけた HMAC から作るので、種を持たないエージェントは、
    /// 同じ指紋になる別の中身を手元で探せません。読んだ中身と登録する中身が
    /// 違えば、指紋が合いません。
    ///
    /// **ただし、守りには数えません。**指紋は人に見せるためにツールの結果へ出すので、
    /// エージェントにも読めます（差し替えたあとの指紋を、そのまま渡せます）。
    /// 登録を守っているのは、**登録用の種が、実行用の種とは別であること**です。
    pub fn fingerprint(&self, contents: &str) -> String {
        let mut mac =
            Hmac::<Sha1>::new_from_slice(&self.seed).expect("HMAC はどんな長さの鍵も受けます");
        mac.update(FINGERPRINT_LABEL);
        mac.update(contents.as_bytes());
        let digest = mac.finalize().into_bytes();
        data_encoding::BASE32_NOPAD.encode(&digest)[..FINGERPRINT_LETTERS].to_owned()
    }

    /// 打たれた指紋が、この中身のものか。大文字小文字と空白は問いません。
    pub fn fingerprint_matches(&self, contents: &str, typed: &str) -> bool {
        let typed: String = typed
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        same(&self.fingerprint(contents), &typed)
    }
}

/// 指紋の長さ。人が出先で打ち返すので短く、種で鍵をかけるので 4 文字で足ります。
const FINGERPRINT_LETTERS: usize = 4;
/// 6 桁の計算と混ざらないように、指紋の計算にだけ付ける印。
const FINGERPRINT_LABEL: &[u8] = b"sshboard-fingerprint:";

/// 比べるのにかかる時間で、何桁目まで合っていたかを漏らさない。
fn same(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}
