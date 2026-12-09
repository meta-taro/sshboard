//! **パスワード管理の入れ物**（SSH とは関係のない、人のふだんの ID とパスワード）。
//!
//! **置き場所は OS の資格情報ストアだけ**です（macOS のキーチェーン /
//! Windows の資格情報マネージャー）。自前の暗号化ファイルは作りません。
//!
//! - 目録（題・ユーザー名・URL・メモ）は JSON で 1 件。**パスワードは目録に入れません。**
//! - パスワードは項目ごとに 1 件（名前は id から作る）。
//! - 解錠の設定も JSON で 1 件。マスターパスワードは **argon2id のハッシュだけ**。
//!
//! **題だけを返す口（[`titles_of`]）を、ほかと分けてあります。**
//! AI の側へ渡してよいのは、これだけです。
//!
//! 解錠はこのアプリの中の関所です。**OS のストアを直接開ける人は止められません**
//! （守りの境目は OS のログインです）。

mod backend;
mod error;
mod index;
mod master;
mod unlock;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests_entries;
#[cfg(test)]
mod tests_unlock;

use serde::{Deserialize, Serialize};

pub use backend::{MemoryBackend, SecretBackend};
pub use error::{Factor, VaultError};
pub use unlock::{
    BiometricCheck, UnlockAttempt, UnlockSettings, DEFAULT_RELOCK_AFTER_SECS, LOCKOUT_SECS,
    ONE_SHOT_WINDOW_SECS, WRONG_LIMIT,
};

use crate::{SecretError, SecretStore};
use index::password_key;

/// OS のストアでの区分名。**sshboard の接続用のものとは別**です。
/// ほかのアプリと揃えるときは、ここ 1 か所を変えます。
pub const LOGINS_SERVICE: &str = "sshboard.logins";
/// 目録（JSON）の名前。
pub const INDEX_KEY: &str = "index";
/// 解錠の設定（JSON）の名前。
pub const SETTINGS_KEY: &str = "unlock-settings";
/// マスターパスワードのハッシュ（argon2id の PHC 文字列）の名前。
pub const MASTER_HASH_KEY: &str = "master-password-hash";
/// 認証アプリの種（base32・`=` なし）の名前。
pub const TOTP_SEED_KEY: &str = "totp-seed";
/// 項目のパスワードの名前の頭。うしろに id が付きます。
pub const PASSWORD_KEY_PREFIX: &str = "password.";
/// 目録の形の版。
pub const INDEX_VERSION: u32 = 1;

/// 1 件の項目。**パスワードは持ちません。**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginEntry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub note: String,
}

/// 新しく足す項目（id はこちらで作ります）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginDraft {
    pub title: String,
    pub username: String,
    pub url: String,
    pub note: String,
}

/// 項目の直し。`None` の欄はそのままにします。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginChange {
    pub title: Option<String>,
    pub username: Option<String>,
    pub url: Option<String>,
    pub note: Option<String>,
}

/// 開いたパスワード。**`Debug` には出しません。**
pub struct Revealed(String);

impl Revealed {
    /// 中身。**ログやエラーへ写さないこと。**
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Revealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Revealed(**伏せています**)")
    }
}

/// **題だけ**を返す。AI の側へ渡してよいのは、これだけです。
///
/// # Errors
///
/// OS のストアが答えない・目録が読めない形のとき。
pub fn titles_of(backend: &impl SecretBackend) -> Result<Vec<String>, VaultError> {
    index::read_titles(backend)
}

fn require_title(title: &str) -> Result<(), VaultError> {
    if title.trim().is_empty() {
        return Err(VaultError::Invalid {
            reason: "題が空です。題を入れてください",
        });
    }
    Ok(())
}

fn require_password(password: &str) -> Result<(), VaultError> {
    if password.is_empty() {
        return Err(VaultError::Invalid {
            reason: "パスワードが空です。パスワードを入れてください",
        });
    }
    Ok(())
}

fn not_found(id: &str) -> VaultError {
    VaultError::NotFound { id: id.to_owned() }
}

/// 直しを当てた、新しい項目（元は変えません）。
fn changed(entry: &LoginEntry, change: LoginChange) -> LoginEntry {
    LoginEntry {
        id: entry.id.clone(),
        title: change.title.unwrap_or_else(|| entry.title.clone()),
        username: change.username.unwrap_or_else(|| entry.username.clone()),
        url: change.url.unwrap_or_else(|| entry.url.clone()),
        note: change.note.unwrap_or_else(|| entry.note.clone()),
    }
}

/// パスワード管理の入れ物。解錠の状態（メモリの中だけ）も、ここが持ちます。
pub struct Vault<B> {
    backend: B,
    gate: unlock::Gate,
}

impl Vault<SecretStore> {
    /// OS の資格情報ストアで開く。
    pub fn open_os() -> Self {
        Self::new(SecretStore::new(LOGINS_SERVICE))
    }
}

impl<B: SecretBackend> Vault<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            gate: unlock::Gate::default(),
        }
    }

    /// 置き場所（テストで中を確かめるため）。
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// 項目の一覧（パスワードなし）。**解錠は要りません。**
    pub fn entries(&self) -> Result<Vec<LoginEntry>, VaultError> {
        index::read(&self.backend)
    }

    /// **題だけ。**[`titles_of`] と同じです。
    pub fn titles(&self) -> Result<Vec<String>, VaultError> {
        titles_of(&self.backend)
    }

    /// 項目とパスワードを足す。
    pub fn add(&self, draft: LoginDraft, password: &str) -> Result<LoginEntry, VaultError> {
        require_title(&draft.title)?;
        require_password(password)?;
        // **先に目録を読む。**読めない目録の上に書き足して、前の項目を失わせない。
        let entries = self.entries()?;
        let entry = LoginEntry {
            id: index::new_id()?,
            title: draft.title,
            username: draft.username,
            url: draft.url,
            note: draft.note,
        };
        let key = password_key(&entry.id);
        self.backend.set(&key, password)?;

        let next = entries
            .into_iter()
            .chain(std::iter::once(entry.clone()))
            .collect();
        let Err(error) = index::write(&self.backend, next) else {
            return Ok(entry);
        };
        // **目録に載らなかったパスワードを、名無しで残さない。**
        match self.backend.delete(&key) {
            Ok(()) | Err(SecretError::NotFound { .. }) => Err(error),
            Err(source) => Err(VaultError::PasswordDeleteFailed {
                id: entry.id,
                source,
            }),
        }
    }

    /// 項目を直す。`new_password` があれば、パスワードも置き換えます。
    pub fn update(
        &self,
        id: &str,
        change: LoginChange,
        new_password: Option<&str>,
    ) -> Result<LoginEntry, VaultError> {
        let entries = self.entries()?;
        let current = entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| not_found(id))?;
        let updated = changed(current, change);
        require_title(&updated.title)?;
        if let Some(password) = new_password {
            require_password(password)?;
            self.backend.set(&password_key(id), password)?;
        }

        let next = entries
            .iter()
            .map(|entry| if entry.id == id { &updated } else { entry })
            .cloned()
            .collect();
        index::write(&self.backend, next)?;
        Ok(updated)
    }

    /// 項目を消す（目録からも、パスワードも）。
    ///
    /// **パスワードを先に消します。**逆の順だと、途中で失敗したときに
    /// 目録に載っていないパスワードが OS のストアに残り、画面から消せなくなります。
    pub fn remove(&self, id: &str) -> Result<(), VaultError> {
        let entries = self.entries()?;
        if !entries.iter().any(|entry| entry.id == id) {
            return Err(not_found(id));
        }
        match self.backend.delete(&password_key(id)) {
            // 前の回に途中まで消えていた分は、消えたものとして先へ進む。
            Ok(()) | Err(SecretError::NotFound { .. }) => {}
            Err(source) => {
                return Err(VaultError::PasswordDeleteFailed {
                    id: id.to_owned(),
                    source,
                })
            }
        }
        let next = entries.into_iter().filter(|entry| entry.id != id).collect();
        index::write(&self.backend, next)
    }

    /// パスワードを開く。**解錠されているときだけ。**
    pub fn reveal(&mut self, id: &str, now: u64) -> Result<Revealed, VaultError> {
        if !self.is_unlocked(now) {
            // **手段が選ばれていないときに、黙って開かない。**
            return Err(if self.unlock_settings()?.has_factor() {
                VaultError::Locked
            } else {
                VaultError::NoFactorConfigured
            });
        }
        if !self.entries()?.iter().any(|entry| entry.id == id) {
            return Err(not_found(id));
        }
        let password = match self.backend.get(&password_key(id)) {
            Ok(password) => password,
            Err(SecretError::NotFound { .. }) => return Err(not_found(id)),
            Err(error) => return Err(error.into()),
        };
        self.gate.after_reveal();
        Ok(Revealed(password))
    }
}
