//! **保存したパスワードを使う口の、歯止め。**サーバーにも端末にも触らない、判定だけの部品です。
//!
//! - **断られた頼みを、すぐには出し直させない。**出し直せると、AI は確かめの窓を
//!   何度でも人の前に出せます（窓が出ているあいだは通知が鳴り、画面の撮影も伏せられます）。
//!   疲れた人は、いずれ中身を読まずに押します
//! - **出先から打てるのは、端末がパスワードを聞いている所だけ。**机の前なら人が窓で端末の
//!   最後の行を読めますが、出先の人には見えません。見えない分を、ここで機械が見ます
//! - **出先の人が読む文**（何を・どこへ）を 1 か所で作る。読ませた文と、指紋を作る文を 2 つにしない

use tokio::time::{Duration, Instant};

/// 断られた（題・打つ先）を、次に出せるようになるまでの長さ。
pub(super) const DECLINED_COOLDOWN: Duration = Duration::from_secs(2 * 60);

/// 続けて断られてよい回数。ここに届いたら、口ごと止めます。
pub(super) const DECLINE_STREAK_LIMIT: u32 = 3;

/// 口ごと止めておく長さ。**人が画面で何か操作すれば、その場で解けます。**
pub(super) const STREAK_PAUSE: Duration = Duration::from_secs(10 * 60);

/// 端末の最後の行に、これが（大文字小文字を問わず）入っていれば、パスワードを聞いていると見ます。
const PASSWORD_WORDS: [&str; 12] = [
    "password",
    "passphrase",
    "passcode",
    "パスワード",
    "パスフレーズ",
    "密码",
    "密碼",
    "비밀번호",
    "암호",
    "passwort",
    "mot de passe",
    "contraseña",
];

/// いま頼みを断る理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    /// その（題・打つ先）は、さっき断られた。
    Declined { secs_left: u64 },
    /// 続けて断られたので、口ごと止めている。
    Paused { secs_left: u64 },
}

/// 人が断ったことの覚え。**メモリの中だけ**（アプリを閉じれば消えます）。
#[derive(Default)]
pub(super) struct DeclineMemory {
    /// 断られた（題・打つ先）と、その時刻。
    declined: Vec<(String, Instant)>,
    /// 続けて断られた回数。使えたら・人が画面で操作したら 0 に戻ります。
    streak: u32,
    /// 口ごと止め始めた時刻。
    paused_at: Option<Instant>,
}

fn key(title: &str, target: &str) -> String {
    format!("{title}\n{target}")
}

fn secs_left(since: Instant, lasts: Duration, now: Instant) -> Option<u64> {
    let left = lasts.checked_sub(now.saturating_duration_since(since))?;
    (!left.is_zero()).then(|| left.as_secs().max(1))
}

impl DeclineMemory {
    /// いま、この頼みを断るべきか。断らないなら `None`。
    pub(super) fn hold(&mut self, title: &str, target: &str, now: Instant) -> Option<Hold> {
        if let Some(paused_at) = self.paused_at {
            match secs_left(paused_at, STREAK_PAUSE, now) {
                Some(secs_left) => return Some(Hold::Paused { secs_left }),
                None => self.person_acted(),
            }
        }
        self.declined
            .retain(|(_, at)| secs_left(*at, DECLINED_COOLDOWN, now).is_some());
        let wanted = key(title, target);
        self.declined
            .iter()
            .find(|(held, _)| *held == wanted)
            .and_then(|(_, at)| secs_left(*at, DECLINED_COOLDOWN, now))
            .map(|secs_left| Hold::Declined { secs_left })
    }

    /// 人が断った。
    pub(super) fn declined(&mut self, title: &str, target: &str, now: Instant) {
        let wanted = key(title, target);
        self.declined.retain(|(held, _)| *held != wanted);
        self.declined.push((wanted, now));
        self.streak += 1;
        if self.streak >= DECLINE_STREAK_LIMIT {
            self.paused_at = Some(now);
        }
    }

    /// 人が許可して、打てた。続けて断られた回数は数え直します。
    pub(super) fn used(&mut self) {
        self.streak = 0;
    }

    /// **人が画面で何か操作した。**口ごとの止めを解きます。
    ///
    /// 断られた（題・打つ先）の覚えは、解きません（同じ頼みは、時間が過ぎるまで出せません）。
    pub(super) fn person_acted(&mut self) {
        self.streak = 0;
        self.paused_at = None;
    }
}

/// **端末の最後の行が、パスワードを聞いている形か。**
///
/// 「password」などの語が入っていて、`:`（全角も）で終わる行だけを、聞いている形と見ます。
/// シェルの入力待ち（`$` や `#` で終わる行）は当たりません。
///
/// **見ているのは行の形だけ**です。入力待ちの行に、同じ形の字を打ちかけておけば当たります。
/// 机の前では人が窓で読みます。出先では、これと、人が読む文と、用途ごとの 6 桁で狭めます。
pub(super) fn asks_for_a_password(last_line: Option<&str>) -> bool {
    let Some(line) = last_line.map(str::trim_end) else {
        return false;
    };
    if !(line.ends_with(':') || line.ends_with('：')) {
        return false;
    }
    let lowered = line.to_lowercase();
    PASSWORD_WORDS.iter().any(|word| lowered.contains(word))
}

/// **出先の人が読む文。**何を・どこへ・Enter を押すか。指紋も、この文から作ります。
pub(super) fn away_contents(title: &str, target: &str, submit: bool) -> String {
    let enter = if submit {
        "打ったあと、Enter も押します"
    } else {
        "Enter は押しません"
    };
    format!("保存したパスワード「{title}」を、{target} へ打ちます。{enter}。\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIKI: &str = "wiki";
    const HERE: &str = "端末 #1（test-a）";

    #[test]
    fn a_declined_request_is_held_for_two_minutes_and_then_let_through() {
        let start = Instant::now();
        let mut memory = DeclineMemory::default();
        memory.declined(WIKI, HERE, start);

        let at_once = memory.hold(WIKI, HERE, start);
        let almost = memory.hold(
            WIKI,
            HERE,
            start + DECLINED_COOLDOWN - Duration::from_secs(1),
        );
        let after = memory.hold(WIKI, HERE, start + DECLINED_COOLDOWN);

        assert_eq!(at_once, Some(Hold::Declined { secs_left: 120 }));
        assert_eq!(almost, Some(Hold::Declined { secs_left: 1 }));
        assert_eq!(after, None, "2 分過ぎても出せない");
    }

    #[test]
    fn another_title_or_another_target_is_not_held_by_one_refusal() {
        let start = Instant::now();
        let mut memory = DeclineMemory::default();
        memory.declined(WIKI, HERE, start);

        assert_eq!(memory.hold("staging db", HERE, start), None);
        assert_eq!(memory.hold(WIKI, "端末 #2（test-a）", start), None);
    }

    #[test]
    fn three_refusals_in_a_row_pause_everything_for_ten_minutes() {
        let start = Instant::now();
        let mut memory = DeclineMemory::default();
        for title in ["a", "b", "c"] {
            memory.declined(title, HERE, start);
        }

        let unrelated = memory.hold("never asked", "端末 #9（other）", start);
        let later = memory.hold("never asked", "端末 #9（other）", start + STREAK_PAUSE);

        assert_eq!(unrelated, Some(Hold::Paused { secs_left: 600 }));
        assert_eq!(later, None, "10 分過ぎても止まったまま");
    }

    #[test]
    fn two_refusals_do_not_pause_and_a_use_starts_the_count_again() {
        let start = Instant::now();
        let mut memory = DeclineMemory::default();
        memory.declined("a", HERE, start);
        memory.declined("b", HERE, start);
        assert_eq!(memory.hold("z", HERE, start), None, "2 回で止まった");

        memory.used();
        memory.declined("c", HERE, start);

        assert_eq!(
            memory.hold("z", HERE, start),
            None,
            "使えたのに数え直していない"
        );
    }

    #[test]
    fn the_person_acting_lifts_the_pause_but_not_the_refusal_of_that_request() {
        let start = Instant::now();
        let mut memory = DeclineMemory::default();
        for title in ["a", "b", "c"] {
            memory.declined(title, HERE, start);
        }

        memory.person_acted();

        assert_eq!(
            memory.hold("z", HERE, start),
            None,
            "人が操作しても解けない"
        );
        assert_eq!(
            memory.hold("a", HERE, start),
            Some(Hold::Declined { secs_left: 120 }),
            "断られた頼みまで出せるようになった"
        );
    }

    #[test]
    fn only_a_line_that_names_a_password_and_ends_with_a_colon_counts_as_a_prompt() {
        for prompt in [
            "Password:",
            "[sudo] password for someone: ",
            "Enter passphrase for key:",
            "パスワード：",
            "Enter PASSWORD: ",
            "Passwort:",
        ] {
            assert!(
                asks_for_a_password(Some(prompt)),
                "聞いている形なのに断る: {prompt}"
            );
        }
        for other in [
            "[someone@box ~]$ ",
            "root@box:/# ",
            "password: accepted, welcome",
            "Username:",
            "mysql> ",
            "",
        ] {
            assert!(
                !asks_for_a_password(Some(other)),
                "聞いていないのに通す: {other}"
            );
        }
        assert!(!asks_for_a_password(None), "行が無いのに通す");
    }

    #[test]
    fn what_the_person_reads_from_away_names_the_title_the_target_and_enter() {
        let with_enter = away_contents(WIKI, HERE, true);
        let without = away_contents(WIKI, HERE, false);

        assert!(with_enter.contains(WIKI) && with_enter.contains(HERE));
        assert!(with_enter.contains("Enter も押します"));
        assert!(without.contains("Enter は押しません"));
        assert_ne!(with_enter, without, "Enter の有無で文が変わらない");
    }
}
