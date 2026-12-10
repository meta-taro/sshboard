//! **保存したパスワードを、AI が読まずに使う**ための形。
//!
//! パスワード管理の入れ物はアプリの側にあります。実行体が知っているのは、
//! この小さな口（[`SavedLogins`]）だけです。
//!
//! - **題だけ**は、閉じていても読めます（AI へ渡してよいのは、これだけ）
//! - パスワードを開けるのは、**入れ物が開いているときだけ**
//! - 開いたパスワード（[`LoginSecret`]）は、打つ所へ渡すだけで、**どこにも書きません**

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use sshboard_credentials::vault::{SecretBackend, Vault, VaultError};
use zeroize::Zeroizing;

/// 開いたパスワード。**`Debug` には出しません。**
///
/// **捨てるときに、メモリの上の控えを 0 で埋めます。**
pub struct LoginSecret(Zeroizing<String>);

impl LoginSecret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    /// 中身。**ログ・帯・エラーへ写さないこと。**
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for LoginSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginSecret(**伏せています**)")
    }
}

/// パスワードを開けなかった理由。**中身に触れる情報は入りません。**
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginRefusal {
    /// その題の項目が無い。
    Unknown,
    /// 同じ題の項目が何件もあって、どれか決められない。
    Ambiguous { count: usize },
    /// 入れ物が閉じている（または、解錠の手段がまだ選ばれていない）。
    Locked,
    /// OS のストアが答えない・読めない形。
    Store(String),
}

/// パスワード管理の入れ物を、実行体から見た形。
///
/// **OS のストアを待つので、呼ぶ側は描画や通信のスレッドの外で呼びます。**
pub trait SavedLogins: Send + Sync {
    /// **題だけ。**閉じていても読めます。
    fn titles(&self) -> Result<Vec<String>, String>;

    /// いま開いているか。
    fn is_unlocked(&self) -> bool;

    /// 題で 1 件、パスワードを開く。**開いているときだけ。**
    fn reveal(&self, title: &str) -> Result<LoginSecret, LoginRefusal>;
}

/// 本物の入れ物（アプリが持っているものと同じ 1 つ）を、[`SavedLogins`] として見せる。
pub struct VaultLogins<B>(pub Arc<Mutex<Vault<B>>>);

fn now_secs() -> u64 {
    // 時計が 1970 年より前なら 0。**0 では、どの解錠も「開いている」になりません**（閉じた側へ倒れる）。
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl<B: SecretBackend + Send> VaultLogins<B> {
    fn vault(&self) -> std::sync::MutexGuard<'_, Vault<B>> {
        // 毒されていても読みます。解錠の状態は入れ物の中にあり、毒では変わりません。
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 同じものを、時刻を渡して（テストのため）。
    pub fn reveal_at(&self, title: &str, now: u64) -> Result<LoginSecret, LoginRefusal> {
        let mut vault = self.vault();
        if !vault.is_unlocked(now) {
            return Err(LoginRefusal::Locked);
        }
        let entries = vault
            .entries()
            .map_err(|error| LoginRefusal::Store(error.to_string()))?;
        let matching: Vec<_> = entries
            .iter()
            .filter(|entry| entry.title.trim() == title)
            .collect();
        let id = match matching.as_slice() {
            [] => return Err(LoginRefusal::Unknown),
            [one] => one.id.clone(),
            many => return Err(LoginRefusal::Ambiguous { count: many.len() }),
        };
        match vault.reveal(&id, now) {
            Ok(revealed) => Ok(LoginSecret::new(revealed.expose().to_owned())),
            Err(VaultError::Locked | VaultError::NoFactorConfigured) => Err(LoginRefusal::Locked),
            Err(VaultError::NotFound { .. }) => Err(LoginRefusal::Unknown),
            Err(other) => Err(LoginRefusal::Store(other.to_string())),
        }
    }
}

impl<B: SecretBackend + Send> SavedLogins for VaultLogins<B> {
    fn titles(&self) -> Result<Vec<String>, String> {
        self.vault().titles().map_err(|error| error.to_string())
    }

    fn is_unlocked(&self) -> bool {
        self.vault().is_unlocked(now_secs())
    }

    fn reveal(&self, title: &str) -> Result<LoginSecret, LoginRefusal> {
        self.reveal_at(title, now_secs())
    }
}

#[cfg(test)]
mod tests {
    use sshboard_credentials::vault::{
        BiometricAvailability, BiometricCheck, LoginDraft, MemoryBackend, UnlockAttempt,
        UnlockSettings,
    };

    use super::*;

    const NOW: u64 = 1_000_000;
    /// **見て分かる偽物。**
    const FAKE: &str = "not-a-real-password";

    struct Passes;

    impl BiometricCheck for Passes {
        fn availability(&self) -> BiometricAvailability {
            BiometricAvailability::Available
        }

        fn confirm(&self) -> Result<(), String> {
            Ok(())
        }
    }

    fn unlock(vault: &mut Vault<MemoryBackend>, now: u64) {
        vault
            .unlock(UnlockAttempt {
                master_password: None,
                totp_code: None,
                biometric: &Passes,
                now,
            })
            .expect("開けられない");
    }

    /// 生体認証だけを選び、開いた入れ物に、題を並べて入れる。
    fn logins(titles: &[&str]) -> VaultLogins<MemoryBackend> {
        let mut vault = Vault::new(MemoryBackend::default());
        vault
            .change_unlock_settings(
                UnlockSettings {
                    biometric: true,
                    ..UnlockSettings::default()
                },
                &Passes,
                NOW,
            )
            .expect("手段を選べない");
        unlock(&mut vault, NOW);
        for title in titles {
            let draft = LoginDraft {
                title: (*title).to_owned(),
                username: "someone".to_owned(),
                url: "https://example.invalid".to_owned(),
                note: "memo".to_owned(),
            };
            vault.add(draft, FAKE, NOW).expect("足せない");
        }
        VaultLogins(Arc::new(Mutex::new(vault)))
    }

    #[test]
    fn titles_are_readable_while_locked_and_carry_nothing_else() {
        let logins = logins(&["staging db", "wiki"]);
        logins.0.lock().unwrap().lock();

        let titles = logins.titles().expect("題が読めない");

        assert_eq!(titles, vec!["staging db".to_owned(), "wiki".to_owned()]);
        let all = titles.join("\n");
        for hidden in ["someone", "example.invalid", "memo", FAKE] {
            assert!(!all.contains(hidden), "題のほかのものが出た: {hidden}");
        }
    }

    #[test]
    fn an_open_vault_reveals_by_title() {
        let logins = logins(&["staging db"]);

        let secret = logins.reveal_at("staging db", NOW).expect("開けない");

        assert_eq!(secret.expose(), FAKE);
        assert!(!format!("{secret:?}").contains(FAKE), "Debug に出た");
    }

    #[test]
    fn a_locked_vault_reveals_nothing() {
        let logins = logins(&["staging db"]);
        logins.0.lock().unwrap().lock();

        let refused = logins.reveal_at("staging db", NOW).unwrap_err();

        assert_eq!(refused, LoginRefusal::Locked);
    }

    #[test]
    fn a_vault_past_its_relock_window_reveals_nothing() {
        let logins = logins(&["staging db"]);
        let window = logins.0.lock().unwrap().unlock_settings().unwrap();

        let refused = logins
            .reveal_at("staging db", NOW + window.relock_after_secs)
            .unwrap_err();

        assert_eq!(refused, LoginRefusal::Locked);
    }

    #[test]
    fn an_unknown_title_and_a_repeated_title_are_told_apart() {
        let logins = logins(&["same", "same"]);

        assert_eq!(
            logins.reveal_at("nothing", NOW).unwrap_err(),
            LoginRefusal::Unknown
        );
        assert_eq!(
            logins.reveal_at("same", NOW).unwrap_err(),
            LoginRefusal::Ambiguous { count: 2 }
        );
    }
}
