//! 目録（JSON で 1 件）の読み書きと、項目の名前の作り方。

use serde::{Deserialize, Serialize};

use super::{LoginEntry, SecretBackend, VaultError, INDEX_KEY, INDEX_VERSION, PASSWORD_KEY_PREFIX};
use crate::SecretError;

/// id の長さ（バイト）。16 進で 16 文字になります。
const ID_BYTES: usize = 8;
/// 読めなかったときに、エラーへ載せる呼び名。
const INDEX_NAME: &str = "目録";

/// 目録の保存の形。
#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    entries: Vec<LoginEntry>,
}

/// 題だけを読むための形。**ほかの欄は型に写しません。**
#[derive(Deserialize)]
struct TitleIndex {
    version: u32,
    entries: Vec<TitleOnly>,
}

#[derive(Deserialize)]
struct TitleOnly {
    title: String,
}

/// 項目のパスワードを置く名前。
pub(super) fn password_key(id: &str) -> String {
    format!("{PASSWORD_KEY_PREFIX}{id}")
}

/// 新しい id（OS の乱数から・16 進 16 文字）。
pub(super) fn new_id() -> Result<String, VaultError> {
    let mut bytes = [0u8; ID_BYTES];
    getrandom::getrandom(&mut bytes).map_err(|_| VaultError::NoRandom)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// 目録の文字列。まだ無ければ `None`。
fn stored(backend: &impl SecretBackend) -> Result<Option<String>, VaultError> {
    match backend.get(INDEX_KEY) {
        Ok(text) => Ok(Some(text)),
        Err(SecretError::NotFound { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// **知らない版は読まない。**新しい形で書かれた目録を、古い形で上書きして失わせないため。
fn known(version: u32) -> Result<(), VaultError> {
    if version == INDEX_VERSION {
        Ok(())
    } else {
        Err(broken())
    }
}

/// **中身は載せない**（JSON の解析エラーには、読んだ文字が入ることがあります）。
fn broken() -> VaultError {
    VaultError::Broken { what: INDEX_NAME }
}

pub(super) fn read(backend: &impl SecretBackend) -> Result<Vec<LoginEntry>, VaultError> {
    let Some(text) = stored(backend)? else {
        return Ok(Vec::new());
    };
    let index: Index = serde_json::from_str(&text).map_err(|_| broken())?;
    known(index.version)?;
    Ok(index.entries)
}

pub(super) fn read_titles(backend: &impl SecretBackend) -> Result<Vec<String>, VaultError> {
    let Some(text) = stored(backend)? else {
        return Ok(Vec::new());
    };
    let index: TitleIndex = serde_json::from_str(&text).map_err(|_| broken())?;
    known(index.version)?;
    Ok(index.entries.into_iter().map(|entry| entry.title).collect())
}

pub(super) fn write(
    backend: &impl SecretBackend,
    entries: Vec<LoginEntry>,
) -> Result<(), VaultError> {
    let index = Index {
        version: INDEX_VERSION,
        entries,
    };
    let text = serde_json::to_string(&index).map_err(|_| broken())?;
    Ok(backend.set(INDEX_KEY, &text)?)
}
