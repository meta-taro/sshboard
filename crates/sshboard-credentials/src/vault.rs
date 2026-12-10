//! **パスワード管理の入れ物**（SSH とは関係のない、人のふだんの ID とパスワード）。
//!
//! **置き場所は OS の資格情報ストアだけ**です（macOS のキーチェーン /
//! Windows の資格情報マネージャー）。自前の暗号化ファイルは作りません。
//!
//! - 項目（題・ユーザー名・URL・メモ）は 1 件ずつ JSON で置く。**パスワードは入れません。**
//! - 項目の id の並びは、32 個ずつに分けて置く（Windows は 1 件 2560 バイトまでのため）。
//! - パスワードは項目ごとに 1 件（名前は id から作る）。
//! - 解錠の設定も JSON で 1 件。マスターパスワードは **argon2id のハッシュだけ**。
//!
//! **題だけを返す口（[`titles_of`]）を、ほかと分けてあります。**
//! AI の側へ渡してよいのは、これだけです。
//!
//! 解錠はこのアプリの中の関所です。**OS のストアを直接開ける人は止められません**
//! （守りの境目は OS のログインです）。

mod backend;
mod biometric;
mod error;
mod index;
mod master;
mod recover;
mod unlock;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests_biometric;
#[cfg(test)]
mod tests_entries;
#[cfg(test)]
mod tests_layout;
#[cfg(test)]
mod tests_recover;
#[cfg(test)]
mod tests_shared;
#[cfg(test)]
mod tests_totp;
#[cfg(test)]
mod tests_unlock;

use serde::{Deserialize, Serialize};

pub use backend::{MemoryBackend, SecretBackend};
pub use biometric::{BiometricAvailability, BiometricCheck, OsBiometric};
pub use error::{Factor, VaultError};
pub use recover::Recovery;
pub use unlock::{
    UnlockAttempt, UnlockSettings, DEFAULT_RELOCK_AFTER_SECS, LOCKOUT_SECS, ONE_SHOT_WINDOW_SECS,
    WRONG_LIMIT,
};

use crate::SecretStore;
use index::{entry_key, password_key};

/// OS のストアでの区分名。**製品の名前を入れません** —— もう 1 つのデスクトップアプリと
/// 同じ場所を読み書きするためです。変えるときは、ここ 1 か所と、相手のアプリを揃えます。
pub const LOGINS_SERVICE: &str = "shared-logins";
/// 目録の根（JSON・id の並びが何件に分かれているか）の名前。
pub const INDEX_KEY: &str = "index";
/// id の並び（JSON）の名前の頭。うしろに 0 からの番号が付きます。
pub const INDEX_CHUNK_KEY_PREFIX: &str = "index.";
/// 項目（JSON・パスワードなし）の名前の頭。うしろに id が付きます。
pub const ENTRY_KEY_PREFIX: &str = "entry.";
/// id の並び 1 件に入れる id の数。
pub const IDS_PER_CHUNK: usize = 32;
/// **1 件に置ける長さ（UTF-16 の単位）。**
///
/// Windows の資格情報マネージャーは 1 件 2560 バイト（UTF-16 で 1280 単位）までです。
/// 余裕を見てここで止め、macOS でも同じ長さで断ります（OS で振る舞いを変えない）。
pub const MAX_ITEM_UTF16_UNITS: usize = 1200;
/// 項目の形の版。
pub const ENTRY_VERSION: u32 = 1;
/// 解錠の設定（JSON）の名前。
pub const SETTINGS_KEY: &str = "unlock-settings";
/// マスターパスワードのハッシュ（argon2id の PHC 文字列）の名前。
pub const MASTER_HASH_KEY: &str = "master-password-hash";
/// 認証アプリの種（base32・`=` なし）の名前。
pub const TOTP_SEED_KEY: &str = "totp-seed";
/// 項目のパスワードの名前の頭。うしろに id が付きます。
pub const PASSWORD_KEY_PREFIX: &str = "password.";
/// 目録の形の版。
pub const INDEX_VERSION: u32 = 2;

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
    index::fits(password, "パスワード")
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
        index::read_entries(&self.backend)
    }

    /// **題だけ。**[`titles_of`] と同じです。
    pub fn titles(&self) -> Result<Vec<String>, VaultError> {
        titles_of(&self.backend)
    }

    /// 項目とパスワードを足す。**解錠されているときだけ。**
    ///
    /// 確かめられることは、何かを書く前に全部確かめます（長さも）。
    /// 置く順は、パスワード → 項目 → id の並び。途中で失敗したら、置いた分を消します。
    pub fn add(
        &self,
        draft: LoginDraft,
        password: &str,
        now: u64,
    ) -> Result<LoginEntry, VaultError> {
        self.require_unlocked(now)?;
        require_title(&draft.title)?;
        require_password(password)?;
        // **先に並びを読んでみる。**読めない目録の上に書き足して、前の項目を失わせない。
        index::read_chunks(&self.backend)?;
        let entry = LoginEntry {
            id: index::new_id()?,
            title: draft.title,
            username: draft.username,
            url: draft.url,
            note: draft.note,
        };
        let text = index::entry_text(&entry)?;

        self.backend.set(&password_key(&entry.id), password)?;
        let placed = self
            .backend
            .set(&entry_key(&entry.id), &text)
            .map_err(VaultError::from)
            .and_then(|()| index::list_id(&self.backend, &entry.id));
        match placed {
            Ok(()) => Ok(entry),
            Err(error) => Err(self.undo_add(&entry.id, error)),
        }
    }

    /// 足しかけた項目とパスワードを消す。**一覧に載らなかったものを、名無しで残さない。**
    ///
    /// 消せたら、元の失敗を返します。消せなかったら、そちらを返します（残ったことを伝える）。
    fn undo_add(&self, id: &str, error: VaultError) -> VaultError {
        let entry_gone = index::discard(&self.backend, &entry_key(id));
        let password_gone = index::discard(&self.backend, &password_key(id));
        match (password_gone, entry_gone) {
            (Err(source), _) => VaultError::PasswordDeleteFailed {
                id: id.to_owned(),
                source,
            },
            (Ok(()), Err(source)) => VaultError::Store(source),
            (Ok(()), Ok(())) => error,
        }
    }

    /// 項目を直す。`new_password` があれば、パスワードも置き換えます。**解錠されているときだけ。**
    ///
    /// 書くのは、その項目の 1 件（とパスワード）だけです。id の並びには触りません。
    /// 同じ項目をもう片方のアプリも直していたら、あとから書いた方が残ります。
    pub fn update(
        &self,
        id: &str,
        change: LoginChange,
        new_password: Option<&str>,
        now: u64,
    ) -> Result<LoginEntry, VaultError> {
        self.require_unlocked(now)?;
        let current = self.listed_entry(id)?;
        let updated = changed(&current, change);
        require_title(&updated.title)?;
        let text = index::entry_text(&updated)?;
        if let Some(password) = new_password {
            require_password(password)?;
            self.backend.set(&password_key(id), password)?;
        }
        self.backend.set(&entry_key(id), &text)?;
        Ok(updated)
    }

    /// 項目を消す（パスワードも、項目も、id の並びからも）。**解錠されているときだけ。**
    ///
    /// **パスワードを先に消します。**逆の順だと、途中で失敗したときに
    /// 一覧に載っていないパスワードが OS のストアに残り、画面から消せなくなります。
    /// 途中で止まっても id は並びに残るので、もう一度消せば片づきます。
    ///
    /// **並びか項目の、どちらかにあれば消します**（書いている途中で止まったものの片づけ）。
    pub fn remove(&self, id: &str, now: u64) -> Result<(), VaultError> {
        self.require_unlocked(now)?;
        let is_known = index::is_listed(&self.backend, id)?
            || index::optional(&self.backend, &entry_key(id))?.is_some();
        if !is_known {
            return Err(not_found(id));
        }
        index::discard(&self.backend, &password_key(id)).map_err(|source| {
            VaultError::PasswordDeleteFailed {
                id: id.to_owned(),
                source,
            }
        })?;
        index::discard(&self.backend, &entry_key(id))?;
        index::unlist_id(&self.backend, id)
    }

    /// 並びにも載っていて、項目もあるもの。
    ///
    /// **片方しか無いものは、もう片方のアプリが書いている途中として、無いものと扱います。**
    fn listed_entry(&self, id: &str) -> Result<LoginEntry, VaultError> {
        if !index::is_listed(&self.backend, id)? {
            return Err(not_found(id));
        }
        index::read_entry(&self.backend, id)?.ok_or_else(|| not_found(id))
    }

    /// パスワードを開く。**解錠されているときだけ。**
    pub fn reveal(&mut self, id: &str, now: u64) -> Result<Revealed, VaultError> {
        self.require_unlocked(now)?;
        self.listed_entry(id)?;
        let password =
            index::optional(&self.backend, &password_key(id))?.ok_or_else(|| not_found(id))?;
        self.gate.after_reveal();
        Ok(Revealed(password))
    }
}
