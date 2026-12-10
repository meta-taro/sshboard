//! OS のストアへの置き方（名前・JSON の形・1 件の長さ）。
//!
//! **Windows の資格情報マネージャーは、1 件 2560 バイト（UTF-16 で 1280 単位）まで**です。
//! 全部を 1 件にまとめると十数件で書けなくなるので、分けて置きます。
//!
//! | 名前 | 中身 |
//! |---|---|
//! | `index` | `{"version":2,"chunks":N}` —— id の並びが何件に分かれているか |
//! | `index.0` … | `{"version":2,"ids":[…]}` —— id を 32 個まで |
//! | `entry.<id>` | `{"version":1,"id","title","username","url","note"}` |
//! | `password.<id>` | パスワード |

use serde::{Deserialize, Serialize};

use super::{
    LoginEntry, SecretBackend, VaultError, ENTRY_KEY_PREFIX, ENTRY_VERSION, IDS_PER_CHUNK,
    INDEX_CHUNK_KEY_PREFIX, INDEX_KEY, INDEX_VERSION, MAX_ITEM_UTF16_UNITS, PASSWORD_KEY_PREFIX,
};
use crate::SecretError;

/// id の長さ（バイト）。16 進で 16 文字になります。
const ID_BYTES: usize = 8;
/// 読めなかった・長すぎたときに、エラーへ載せる呼び名。
const INDEX_NAME: &str = "目録";
const ENTRY_NAME: &str = "項目";

/// 目録の根。
#[derive(Serialize, Deserialize)]
struct Root {
    version: u32,
    chunks: usize,
}

/// id の並びの 1 件。
#[derive(Serialize, Deserialize)]
struct Chunk {
    version: u32,
    ids: Vec<String>,
}

/// 項目の保存の形。
#[derive(Serialize, Deserialize)]
struct StoredEntry {
    version: u32,
    #[serde(flatten)]
    entry: LoginEntry,
}

/// 題だけを読むための形。**ほかの欄は型に写しません。**
#[derive(Deserialize)]
struct StoredTitle {
    version: u32,
    title: String,
}

/// 項目（パスワードなし）を置く名前。
pub(super) fn entry_key(id: &str) -> String {
    format!("{ENTRY_KEY_PREFIX}{id}")
}

/// 項目のパスワードを置く名前。
pub(super) fn password_key(id: &str) -> String {
    format!("{PASSWORD_KEY_PREFIX}{id}")
}

/// id の並びの、何番目かを置く名前。
pub(super) fn chunk_key(number: usize) -> String {
    format!("{INDEX_CHUNK_KEY_PREFIX}{number}")
}

/// 新しい id（OS の乱数から・16 進 16 文字）。
pub(super) fn new_id() -> Result<String, VaultError> {
    let mut bytes = [0u8; ID_BYTES];
    getrandom::getrandom(&mut bytes).map_err(|_| VaultError::NoRandom)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// **1 件に置ける長さか。**超えるものを OS へ渡すと、Windows でだけ書けずに落ちます。
pub(super) fn fits(value: &str, what: &'static str) -> Result<(), VaultError> {
    if value.encode_utf16().count() > MAX_ITEM_UTF16_UNITS {
        return Err(VaultError::TooLarge {
            what,
            limit: MAX_ITEM_UTF16_UNITS,
        });
    }
    Ok(())
}

/// 長さを確かめてから置く。**入れ物からの書き込みは、みなここを通します。**
pub(super) fn put(
    backend: &impl SecretBackend,
    key: &str,
    value: &str,
    what: &'static str,
) -> Result<(), VaultError> {
    fits(value, what)?;
    Ok(backend.set(key, value)?)
}

/// 取り出す。まだ無ければ `None`。
pub(super) fn optional(
    backend: &impl SecretBackend,
    key: &str,
) -> Result<Option<String>, VaultError> {
    match backend.get(key) {
        Ok(text) => Ok(Some(text)),
        Err(SecretError::NotFound { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// 消す。**もう無いものは、消えたものとして扱う**（前の回に途中まで消えていた分）。
pub(super) fn discard(backend: &impl SecretBackend, key: &str) -> Result<(), SecretError> {
    match backend.delete(key) {
        Ok(()) | Err(SecretError::NotFound { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}

/// **中身は載せない**（JSON の解析エラーには、読んだ文字が入ることがあります）。
fn broken(what: &'static str) -> VaultError {
    VaultError::Broken { what }
}

/// **知らない版は読まない。**新しい形で書かれたものを、古い形で上書きして失わせないため。
fn known(found: u32, expected: u32, what: &'static str) -> Result<(), VaultError> {
    if found == expected {
        Ok(())
    } else {
        Err(broken(what))
    }
}

// ── id の並び ─────────────────────────────────────────

/// id の並び（置いてある分け方のまま）。
///
/// **根が言う件数より少なければ断ります**（少ない一覧を、全部だと思わせない）。
pub(super) fn read_chunks(backend: &impl SecretBackend) -> Result<Vec<Vec<String>>, VaultError> {
    let Some(text) = optional(backend, INDEX_KEY)? else {
        return Ok(Vec::new());
    };
    let root: Root = serde_json::from_str(&text).map_err(|_| broken(INDEX_NAME))?;
    known(root.version, INDEX_VERSION, INDEX_NAME)?;
    (0..root.chunks)
        .map(|number| read_chunk(backend, number))
        .collect()
}

fn read_chunk(backend: &impl SecretBackend, number: usize) -> Result<Vec<String>, VaultError> {
    let text = optional(backend, &chunk_key(number))?.ok_or_else(|| broken(INDEX_NAME))?;
    let chunk: Chunk = serde_json::from_str(&text).map_err(|_| broken(INDEX_NAME))?;
    known(chunk.version, INDEX_VERSION, INDEX_NAME)?;
    Ok(chunk.ids)
}

/// その id が、並びに載っているか。
pub(super) fn is_listed(backend: &impl SecretBackend, id: &str) -> Result<bool, VaultError> {
    Ok(read_chunks(backend)?
        .iter()
        .flatten()
        .any(|listed| listed == id))
}

/// 並びに、自分の id を足す。
pub(super) fn list_id(backend: &impl SecretBackend, id: &str) -> Result<(), VaultError> {
    rewrite_ids(backend, id, true)
}

/// 並びから、自分の id を外す。
pub(super) fn unlist_id(backend: &impl SecretBackend, id: &str) -> Result<(), VaultError> {
    rewrite_ids(backend, id, false)
}

/// **並びを、書く直前に読み直して置き直す。**変えるのは自分の id だけです。
///
/// もう 1 つのアプリが同じ場所を読み書きします。先に読んでおいた並びで書くと、
/// そのあいだにもう片方が足した id を落とします。
///
/// ついでに、**項目の無い id を外します**（消している途中で止まった分の片づけ）。
/// 足す側は「項目 → 並び」の順で書くので、項目の無い id は、消しかけのものだけです。
fn rewrite_ids(backend: &impl SecretBackend, own: &str, keeps_own: bool) -> Result<(), VaultError> {
    let chunks = read_chunks(backend)?;
    let others = chunks
        .iter()
        .flatten()
        .filter(|listed| *listed != own)
        .filter_map(|listed| match optional(backend, &entry_key(listed)) {
            Ok(Some(_)) => Some(Ok(listed.clone())),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<Vec<String>, VaultError>>()?;
    let ids: Vec<String> = others
        .into_iter()
        .chain(keeps_own.then(|| own.to_owned()))
        .collect();
    write_ids(backend, &chunks, &ids)
}

/// 並びのうしろへ、まだ載っていない id を足す（並びから落ちた項目を戻すとき）。
///
/// **書く直前に読み直します**（[`rewrite_ids`] と同じ理由）。
/// **足すだけです** —— 項目の無い id の片づけは、ここではしません。
pub(super) fn append_ids(backend: &impl SecretBackend, new: &[String]) -> Result<(), VaultError> {
    let chunks = read_chunks(backend)?;
    let listed: Vec<String> = chunks.iter().flatten().cloned().collect();
    let added = new.iter().filter(|id| !listed.contains(id)).cloned();
    let ids: Vec<String> = listed.iter().cloned().chain(added).collect();
    write_ids(backend, &chunks, &ids)
}

/// id の並びを置き直す（32 個ずつに詰める）。**変わった件だけを書きます。**
///
/// 順は、並び → 根 → 余った並びの削除。どこで止まっても、根が指す並びは揃っています。
pub(super) fn write_ids(
    backend: &impl SecretBackend,
    old: &[Vec<String>],
    ids: &[String],
) -> Result<(), VaultError> {
    let new: Vec<&[String]> = ids.chunks(IDS_PER_CHUNK).collect();
    for (number, chunk) in new.iter().enumerate() {
        if old.get(number).map(Vec::as_slice) == Some(*chunk) {
            continue;
        }
        let stored = Chunk {
            version: INDEX_VERSION,
            ids: chunk.to_vec(),
        };
        put_json(backend, &chunk_key(number), &stored, INDEX_NAME)?;
    }
    if new.len() != old.len() {
        let root = Root {
            version: INDEX_VERSION,
            chunks: new.len(),
        };
        put_json(backend, INDEX_KEY, &root, INDEX_NAME)?;
    }
    for number in new.len()..old.len() {
        discard(backend, &chunk_key(number))?;
    }
    Ok(())
}

fn put_json(
    backend: &impl SecretBackend,
    key: &str,
    value: &impl Serialize,
    what: &'static str,
) -> Result<(), VaultError> {
    let text = serde_json::to_string(value).map_err(|_| broken(what))?;
    put(backend, key, &text, what)
}

// ── 項目 ──────────────────────────────────────────────

/// 項目を置く形にする。**長すぎれば、ここで断ります**（何かを書く前に分かるように）。
pub(super) fn entry_text(entry: &LoginEntry) -> Result<String, VaultError> {
    let stored = StoredEntry {
        version: ENTRY_VERSION,
        entry: entry.clone(),
    };
    let text = serde_json::to_string(&stored).map_err(|_| broken(ENTRY_NAME))?;
    fits(&text, ENTRY_NAME)?;
    Ok(text)
}

/// 項目 1 件。無ければ `None`。
pub(super) fn read_entry(
    backend: &impl SecretBackend,
    id: &str,
) -> Result<Option<LoginEntry>, VaultError> {
    let Some(text) = optional(backend, &entry_key(id))? else {
        return Ok(None);
    };
    let stored: StoredEntry = serde_json::from_str(&text).map_err(|_| broken(ENTRY_NAME))?;
    known(stored.version, ENTRY_VERSION, ENTRY_NAME)?;
    if stored.entry.id != id {
        return Err(broken(ENTRY_NAME));
    }
    Ok(Some(stored.entry))
}

/// 全部の項目（並びの順）。
///
/// **並びに id があるのに項目が無いものは、飛ばします** —— 消している途中で止まった分で、
/// パスワードはもうありません。次に消し直せば、並びからも片づきます。
pub(super) fn read_entries(backend: &impl SecretBackend) -> Result<Vec<LoginEntry>, VaultError> {
    read_chunks(backend)?
        .iter()
        .flatten()
        .filter_map(|id| read_entry(backend, id).transpose())
        .collect()
}

/// 全部の題（並びの順）。
pub(super) fn read_titles(backend: &impl SecretBackend) -> Result<Vec<String>, VaultError> {
    read_chunks(backend)?
        .iter()
        .flatten()
        .filter_map(|id| read_title(backend, id).transpose())
        .collect()
}

fn read_title(backend: &impl SecretBackend, id: &str) -> Result<Option<String>, VaultError> {
    let Some(text) = optional(backend, &entry_key(id))? else {
        return Ok(None);
    };
    let stored: StoredTitle = serde_json::from_str(&text).map_err(|_| broken(ENTRY_NAME))?;
    known(stored.version, ENTRY_VERSION, ENTRY_NAME)?;
    Ok(Some(stored.title))
}
