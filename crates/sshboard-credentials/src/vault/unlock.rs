//! **解錠。**人が選んだ手段（生体認証・マスターパスワード・認証アプリの 6 桁）が
//! **全部**通ったときだけ開きます。
//!
//! 6 桁の扱いは、出先の許可（6 桁）と同じです —— 1 度使った数字は通さず、
//! 続けて違えば止めます。こちらは画面の前の人が相手なので、
//! 止めるのは「登録し直すまで」ではなく、数分です。

use serde::{Deserialize, Serialize};

use super::{
    index, master, BiometricAvailability, BiometricCheck, Factor, SecretBackend, Vault, VaultError,
    MASTER_HASH_KEY, SETTINGS_KEY, TOTP_SEED_KEY,
};
use crate::{OneTimeKey, Verdict};

/// 読めなかった・長すぎたときに、エラーへ載せる呼び名。
const SETTINGS_NAME: &str = "解錠の設定";
const SEED_NAME: &str = "認証アプリの種";

/// 続けて違ってよい回数。
pub const WRONG_LIMIT: u32 = 5;
/// 止めておく長さ（秒）。
pub const LOCKOUT_SECS: u64 = 300;
/// 開けたままにしておく長さの既定（秒）。
pub const DEFAULT_RELOCK_AFTER_SECS: u64 = 300;
/// 「毎回聞く」（`relock_after_secs = 0`）のとき、解錠から 1 回開くまでに待つ長さ（秒）。
pub const ONE_SHOT_WINDOW_SECS: u64 = 60;

/// 解錠の設定。**選んだ手段は全部要ります。**
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnlockSettings {
    pub biometric: bool,
    pub master_password: bool,
    pub totp: bool,
    /// 開けたままにしておく長さ（秒）。**0 は、パスワードを開くたびに聞く。**
    pub relock_after_secs: u64,
}

impl Default for UnlockSettings {
    fn default() -> Self {
        Self {
            biometric: false,
            master_password: false,
            totp: false,
            relock_after_secs: DEFAULT_RELOCK_AFTER_SECS,
        }
    }
}

impl UnlockSettings {
    /// 手段が 1 つでも選ばれているか。
    pub fn has_factor(&self) -> bool {
        self.biometric || self.master_password || self.totp
    }
}

/// 解錠の 1 回の試み。**`Debug` には、打たれたものを出しません。**
pub struct UnlockAttempt<'a> {
    pub master_password: Option<&'a str>,
    pub totp_code: Option<&'a str>,
    pub biometric: &'a dyn BiometricCheck,
    /// いまの時刻（UNIX 秒）。
    pub now: u64,
}

impl std::fmt::Debug for UnlockAttempt<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const HIDDEN: &str = "**伏せています**";
        f.debug_struct("UnlockAttempt")
            .field("master_password", &self.master_password.map(|_| HIDDEN))
            .field("totp_code", &self.totp_code.map(|_| HIDDEN))
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// 開けた時刻と、そのときの「開けたままにしておく長さ」。
#[derive(Clone, Copy)]
struct Opened {
    at: u64,
    relock_after_secs: u64,
}

/// 解錠の状態。**メモリの中だけ**（アプリを閉じれば、閉じた状態に戻ります）。
#[derive(Default)]
pub(super) struct Gate {
    opened: Option<Opened>,
    /// 前に通した 6 桁の区切り。これ以前の数字は通しません。
    last_step: Option<u64>,
    /// 続けて違った回数。通れば 0 に戻ります。
    wrong: u32,
    /// この時刻まで止めている。
    locked_out_until: Option<u64>,
    /// 登録の途中の種。**6 桁で確かめるまで、OS のストアには置きません。**
    pending_totp: Option<OneTimeKey>,
}

impl Gate {
    fn is_open(&self, now: u64) -> bool {
        self.opened.is_some_and(|opened| {
            let window = if opened.relock_after_secs == 0 {
                ONE_SHOT_WINDOW_SECS
            } else {
                opened.relock_after_secs
            };
            // 時計が巻き戻っていたら（`now < at`）、開いているとは見なさない。
            now.checked_sub(opened.at)
                .is_some_and(|elapsed| elapsed < window)
        })
    }

    /// パスワードを 1 つ開いたあと。「毎回聞く」なら、ここで閉じます。
    pub(super) fn after_reveal(&mut self) {
        if self
            .opened
            .is_some_and(|opened| opened.relock_after_secs == 0)
        {
            self.opened = None;
        }
    }

    fn refuse_if_locked_out(&mut self, now: u64) -> Result<(), VaultError> {
        match self.locked_out_until {
            Some(until) if now < until => Err(VaultError::LockedOut {
                secs_left: until - now,
            }),
            _ => {
                self.locked_out_until = None;
                Ok(())
            }
        }
    }

    /// 違った回数を 1 つ数え、残りの回数を返す。上限に届いたら止めます。
    fn count_wrong(&mut self, now: u64) -> Result<u32, VaultError> {
        self.wrong += 1;
        if self.wrong < WRONG_LIMIT {
            return Ok(WRONG_LIMIT - self.wrong);
        }
        self.wrong = 0;
        self.opened = None;
        self.locked_out_until = Some(now.saturating_add(LOCKOUT_SECS));
        Err(VaultError::LockedOut {
            secs_left: LOCKOUT_SECS,
        })
    }
}

/// 生体認証で確かめる。**使えないなら、窓を出さずに断ります。**
fn confirm_biometric(biometric: &dyn BiometricCheck) -> Result<(), VaultError> {
    if let BiometricAvailability::Unavailable { reason } = biometric.availability() {
        return Err(VaultError::BiometricUnavailable { reason });
    }
    biometric
        .confirm()
        .map_err(|detail| VaultError::BiometricRefused { detail })
}

impl<B: SecretBackend> Vault<B> {
    /// いまの解錠の設定（まだ無ければ、何も選ばれていない既定）。
    ///
    /// **読めない形なら、既定へ戻さずに断ります**（戻すと「最初の 1 回」の扱いになり、
    /// 解錠なしで設定を書き換えられてしまいます）。
    pub fn unlock_settings(&self) -> Result<UnlockSettings, VaultError> {
        match self.stored(SETTINGS_KEY)? {
            None => Ok(UnlockSettings::default()),
            Some(text) => serde_json::from_str(&text).map_err(|_| VaultError::Broken {
                what: SETTINGS_NAME,
            }),
        }
    }

    /// 解錠する。**選ばれている手段が全部通ったときだけ。**
    ///
    /// 見る順は、マスターパスワード → 6 桁 → 生体認証。**6 桁を「使った」と記すのは、
    /// 全部が通ったあと**です（ほかの手段で落ちた回に、数字を無駄にさせない）。
    /// OS の窓を出すのも、ほかの手段が通ったあとだけです。
    pub fn unlock(&mut self, attempt: UnlockAttempt<'_>) -> Result<(), VaultError> {
        let settings = self.unlock_settings()?;
        if !settings.has_factor() {
            return Err(VaultError::NoFactorConfigured);
        }
        self.gate.refuse_if_locked_out(attempt.now)?;

        if settings.master_password {
            self.check_master(attempt.master_password, attempt.now)?;
        }
        let step = if settings.totp {
            Some(self.check_code(attempt.totp_code, attempt.now)?)
        } else {
            None
        };
        if settings.biometric {
            confirm_biometric(attempt.biometric)?;
        }

        self.gate.last_step = step.or(self.gate.last_step);
        self.gate.wrong = 0;
        self.gate.opened = Some(Opened {
            at: attempt.now,
            relock_after_secs: settings.relock_after_secs,
        });
        Ok(())
    }

    /// 閉じる。
    pub fn lock(&mut self) {
        self.gate.opened = None;
    }

    /// いま開いているか。
    pub fn is_unlocked(&self, now: u64) -> bool {
        self.gate.is_open(now)
    }

    /// **人が使っているあいだ、閉じるまでの時間を数え直す。**
    ///
    /// 開いているときだけ効きます（閉じたものは開きません）。
    /// 「毎回聞く」（`relock_after_secs = 0`）では延ばしません。
    pub fn keep_open(&mut self, now: u64) {
        if !self.gate.is_open(now) {
            return;
        }
        self.gate.opened = self.gate.opened.map(|opened| Opened {
            at: if opened.relock_after_secs == 0 {
                opened.at
            } else {
                now
            },
            ..opened
        });
    }

    /// 解錠の設定を変える。**解錠が要ります**（まだ何も選ばれていない最初の 1 回を除く）。
    ///
    /// **生体認証を新しく選ぶときは、その場で 1 回通します**（OS の窓が出ます）。
    /// この機械で使えない・通らないものを選ばせて、人が自分を締め出さないためです。
    /// すでに選んであるもの・外すものには、聞きません。
    pub fn change_unlock_settings(
        &mut self,
        settings: UnlockSettings,
        biometric: &dyn BiometricCheck,
        now: u64,
    ) -> Result<(), VaultError> {
        self.require_open_once_configured(now)?;
        let is_adding_biometric = settings.biometric && !self.unlock_settings()?.biometric;
        if settings.master_password && self.stored(MASTER_HASH_KEY)?.is_none() {
            return Err(VaultError::FactorNotReady(Factor::MasterPassword));
        }
        if settings.totp && self.stored(TOTP_SEED_KEY)?.is_none() {
            return Err(VaultError::FactorNotReady(Factor::Totp));
        }
        if is_adding_biometric {
            confirm_biometric(biometric)?;
        }
        self.write_settings(settings)?;

        // 長さは、いま開いている分にも効かせる。手段を全部外したら、開いたままにしない。
        self.gate.opened = self
            .gate
            .opened
            .filter(|_| settings.has_factor())
            .map(|opened| Opened {
                relock_after_secs: settings.relock_after_secs,
                ..opened
            });
        Ok(())
    }

    /// マスターパスワードを置く・変える。**すでにあれば、いまのものが要ります。**
    ///
    /// 置くのはハッシュだけです。いまのものを間違えた回数は、解錠の間違いと一緒に数えます。
    pub fn set_master_password(
        &mut self,
        current: Option<&str>,
        new: &str,
        now: u64,
    ) -> Result<(), VaultError> {
        if new.is_empty() {
            return Err(VaultError::Invalid {
                reason: "マスターパスワードが空です。マスターパスワードを入れてください",
            });
        }
        self.gate.refuse_if_locked_out(now)?;
        match self.stored(MASTER_HASH_KEY)? {
            Some(stored) => {
                let typed = current.ok_or(VaultError::CurrentMasterPasswordRequired)?;
                self.match_master(typed, &stored, now)?;
            }
            None => self.require_open_once_configured(now)?,
        }
        index::put(
            &self.backend,
            MASTER_HASH_KEY,
            &master::hash(new)?,
            "マスターパスワードのハッシュ",
        )
    }

    /// **認証アプリの登録をはじめる。**種を作って返します（人が認証アプリへ写します）。
    ///
    /// **まだ置きません。**[`Vault::confirm_totp_enrollment`] で 6 桁が合うまで、
    /// 前の種も設定もそのままです（写し損ねた種で、自分を締め出させない）。
    pub fn begin_totp_enrollment(&mut self, now: u64) -> Result<OneTimeKey, VaultError> {
        self.require_open_once_configured(now)?;
        let key = OneTimeKey::generate();
        self.gate.pending_totp = Some(key.clone());
        Ok(key)
    }

    /// **認証アプリの登録を確かめる。**写した先の 6 桁が合えば、種を置いて 6 桁を選びます。
    ///
    /// 合わなければ、何も変えません（もう一度打てます）。
    ///
    /// 置く順は、種 → 設定。確かめに使った数字は、解錠には使えません。
    pub fn confirm_totp_enrollment(&mut self, code: &str, now: u64) -> Result<(), VaultError> {
        self.require_open_once_configured(now)?;
        self.gate.refuse_if_locked_out(now)?;
        let key = self
            .gate
            .pending_totp
            .clone()
            .ok_or(VaultError::NoEnrollmentInProgress)?;
        let step = match key.check(code, now, None) {
            Verdict::Accepted { step } => step,
            Verdict::AlreadyUsed => return Err(VaultError::CodeAlreadyUsed),
            Verdict::Wrong => {
                return Err(VaultError::WrongCode {
                    attempts_left: self.gate.count_wrong(now)?,
                })
            }
        };
        let settings = UnlockSettings {
            totp: true,
            ..self.unlock_settings()?
        };
        index::put(&self.backend, TOTP_SEED_KEY, &key.to_text(), SEED_NAME)?;
        self.write_settings(settings)?;

        self.gate.pending_totp = None;
        self.gate.last_step = Some(step);
        self.gate.wrong = 0;
        Ok(())
    }

    /// 解錠されているか。**手段が選ばれていないときに、黙って通さない。**
    pub(super) fn require_unlocked(&self, now: u64) -> Result<(), VaultError> {
        if self.is_unlocked(now) {
            return Ok(());
        }
        Err(if self.unlock_settings()?.has_factor() {
            VaultError::Locked
        } else {
            VaultError::NoFactorConfigured
        })
    }

    fn write_settings(&self, settings: UnlockSettings) -> Result<(), VaultError> {
        let text = serde_json::to_string(&settings).map_err(|_| VaultError::Broken {
            what: SETTINGS_NAME,
        })?;
        index::put(&self.backend, SETTINGS_KEY, &text, SETTINGS_NAME)
    }

    /// 手段が 1 つでも選ばれたあとは、開いているときだけ通す。
    fn require_open_once_configured(&self, now: u64) -> Result<(), VaultError> {
        if self.unlock_settings()?.has_factor() && !self.is_unlocked(now) {
            return Err(VaultError::Locked);
        }
        Ok(())
    }

    /// 取り出す。まだ無ければ `None`。
    fn stored(&self, key: &str) -> Result<Option<String>, VaultError> {
        index::optional(&self.backend, key)
    }

    fn check_master(&mut self, typed: Option<&str>, now: u64) -> Result<(), VaultError> {
        let typed = typed.ok_or(VaultError::FactorMissing(Factor::MasterPassword))?;
        let stored = self
            .stored(MASTER_HASH_KEY)?
            .ok_or(VaultError::FactorNotReady(Factor::MasterPassword))?;
        self.match_master(typed, &stored, now)
    }

    fn match_master(&mut self, typed: &str, stored: &str, now: u64) -> Result<(), VaultError> {
        if master::matches(typed, stored)? {
            return Ok(());
        }
        Err(VaultError::WrongMasterPassword {
            attempts_left: self.gate.count_wrong(now)?,
        })
    }

    /// 6 桁を見る。通ったら、その区切りを返します（**まだ「使った」とは記しません**）。
    fn check_code(&mut self, typed: Option<&str>, now: u64) -> Result<u64, VaultError> {
        let typed = typed.ok_or(VaultError::FactorMissing(Factor::Totp))?;
        let text = self
            .stored(TOTP_SEED_KEY)?
            .ok_or(VaultError::FactorNotReady(Factor::Totp))?;
        let key = OneTimeKey::from_text(&text).ok_or(VaultError::Broken { what: SEED_NAME })?;
        match key.check(typed, now, self.gate.last_step) {
            Verdict::Accepted { step } => Ok(step),
            Verdict::AlreadyUsed => Err(VaultError::CodeAlreadyUsed),
            Verdict::Wrong => Err(VaultError::WrongCode {
                attempts_left: self.gate.count_wrong(now)?,
            }),
        }
    }
}
