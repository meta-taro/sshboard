//! テスト用の、偽のパスワード管理。**出てくる値は、見て分かる偽物です。**

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use sshboard_engine::{LoginRefusal, LoginSecret, SavedLogins};

/// どの題でも、開くとこれが出ます（偽物）。
pub const FAKE_PASSWORD: &str = "not-a-real-password-7";

/// 題を並べただけの入れ物。開け閉めはテストが決めます。
pub struct FakeLogins {
    titles: Vec<String>,
    unlocked: AtomicBool,
    revealed: AtomicUsize,
}

impl FakeLogins {
    pub fn unlocked(titles: &[&str]) -> Self {
        Self {
            titles: titles.iter().map(|title| (*title).to_owned()).collect(),
            unlocked: AtomicBool::new(true),
            revealed: AtomicUsize::new(0),
        }
    }

    pub fn locked(titles: &[&str]) -> Self {
        let logins = Self::unlocked(titles);
        logins.set_unlocked(false);
        logins
    }

    pub fn set_unlocked(&self, unlocked: bool) {
        self.unlocked.store(unlocked, Ordering::SeqCst);
    }

    /// パスワードを開いた回数。**断ったのに開いていないか**を見るため。
    pub fn revealed(&self) -> usize {
        self.revealed.load(Ordering::SeqCst)
    }
}

impl SavedLogins for FakeLogins {
    fn titles(&self) -> Result<Vec<String>, String> {
        Ok(self.titles.clone())
    }

    fn is_unlocked(&self) -> bool {
        self.unlocked.load(Ordering::SeqCst)
    }

    fn reveal(&self, title: &str) -> Result<LoginSecret, LoginRefusal> {
        if !self.is_unlocked() {
            return Err(LoginRefusal::Locked);
        }
        match self.titles.iter().filter(|held| *held == title).count() {
            0 => Err(LoginRefusal::Unknown),
            1 => {
                self.revealed.fetch_add(1, Ordering::SeqCst);
                Ok(LoginSecret::new(FAKE_PASSWORD.to_owned()))
            }
            count => Err(LoginRefusal::Ambiguous { count }),
        }
    }
}
