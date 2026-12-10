//! パスワード管理の置き場所。**本物は OS の資格情報ストアだけ**です
//! （自前の暗号化ファイルは作りません）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use crate::{SecretError, SecretStore};

/// 名前で 1 件ずつ出し入れする口。
pub trait SecretBackend {
    /// 取り出す。無ければ [`SecretError::NotFound`]。
    fn get(&self, key: &str) -> Result<String, SecretError>;
    /// 入れる（あれば置き換える）。
    fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    /// 消す。無ければ [`SecretError::NotFound`]。
    fn delete(&self, key: &str) -> Result<(), SecretError>;
    /// 置いてある名前のうち、`prefix` で始まるもの（順は決まっていません）。**値は読みません。**
    ///
    /// 並べる口の無い置き場所では [`SecretError::Unsupported`]。
    fn names_with_prefix(&self, prefix: &str) -> Result<Vec<String>, SecretError>;
}

impl SecretBackend for SecretStore {
    fn get(&self, key: &str) -> Result<String, SecretError> {
        SecretStore::get(self, key)
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.put(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        SecretStore::delete(self, key)
    }

    fn names_with_prefix(&self, prefix: &str) -> Result<Vec<String>, SecretError> {
        SecretStore::names_with_prefix(self, prefix)
    }
}

/// **テスト用**の置き場所（メモリの中だけ・プロセスが終われば消えます）。
///
/// 製品の経路では使いません。下流の crate のテストから使えるように公開しています。
#[derive(Default)]
pub struct MemoryBackend {
    items: Mutex<BTreeMap<String, String>>,
    broken_writes: Mutex<BTreeSet<String>>,
    broken_deletes: Mutex<BTreeSet<String>>,
    /// 1 件に置ける長さ（UTF-16 の単位）。`None` なら見ません。
    item_limit: Option<usize>,
}

impl std::fmt::Debug for MemoryBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // **値は出さない。**名前だけ。
        f.debug_struct("MemoryBackend")
            .field("keys", &self.keys())
            .finish()
    }
}

impl MemoryBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// **1 件の長さに上限のある置き場所**（Windows の資格情報マネージャーの再現）。
    ///
    /// 長さは UTF-16 の単位で数えます。超える書き込みは失敗します。
    pub fn with_item_limit(utf16_units: usize) -> Self {
        Self {
            item_limit: Some(utf16_units),
            ..Self::default()
        }
    }

    /// いま入っている名前（値は返しません）。
    pub fn keys(&self) -> Vec<String> {
        guard(&self.items).keys().cloned().collect()
    }

    /// この名前への書き込みを失敗させる（OS のストアが答えないときの再現）。
    pub fn break_writes(&self, key: &str) {
        guard(&self.broken_writes).insert(key.to_owned());
    }

    /// この名前の削除を失敗させる。
    pub fn break_deletes(&self, key: &str) {
        guard(&self.broken_deletes).insert(key.to_owned());
    }
}

/// 毒されていても中身を取る（テスト用の置き場所なので、前の panic で止めない）。
fn guard<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn not_found(key: &str) -> SecretError {
    SecretError::NotFound {
        reference: key.to_owned(),
    }
}

fn broken() -> SecretError {
    SecretError::Store("テスト用に失敗させています".to_owned())
}

impl SecretBackend for MemoryBackend {
    fn get(&self, key: &str) -> Result<String, SecretError> {
        guard(&self.items)
            .get(key)
            .cloned()
            .ok_or_else(|| not_found(key))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        if guard(&self.broken_writes).contains(key) {
            return Err(broken());
        }
        let too_long = self
            .item_limit
            .is_some_and(|limit| value.encode_utf16().count() > limit);
        if too_long {
            // **値は載せない。**
            return Err(SecretError::Store(
                "1 件に置ける長さを超えています（テスト用の上限）".to_owned(),
            ));
        }
        guard(&self.items).insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        if guard(&self.broken_deletes).contains(key) {
            return Err(broken());
        }
        guard(&self.items)
            .remove(key)
            .map(|_| ())
            .ok_or_else(|| not_found(key))
    }

    fn names_with_prefix(&self, prefix: &str) -> Result<Vec<String>, SecretError> {
        Ok(guard(&self.items)
            .keys()
            .filter(|key| key.starts_with(prefix))
            .cloned()
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 入れたものを取り出せて_消すと無くなる() {
        let backend = MemoryBackend::new();
        backend.set("a", "pw-1").unwrap();
        assert_eq!(backend.get("a").unwrap(), "pw-1");

        backend.set("a", "pw-2").unwrap();
        assert_eq!(backend.get("a").unwrap(), "pw-2");

        backend.delete("a").unwrap();
        assert!(matches!(
            backend.get("a"),
            Err(SecretError::NotFound { .. })
        ));
        assert!(matches!(
            backend.delete("a"),
            Err(SecretError::NotFound { .. })
        ));
    }

    #[test]
    fn 頭の合う名前だけを並べる_値は返さない() {
        let backend = MemoryBackend::new();
        backend.set("entry.a", "pw-1").unwrap();
        backend.set("entry.b", "pw-2").unwrap();
        backend.set("password.a", "pw-3").unwrap();

        let names = backend.names_with_prefix("entry.").unwrap();

        assert_eq!(names, vec!["entry.a".to_owned(), "entry.b".to_owned()]);
    }

    #[test]
    fn 壊した名前だけが失敗する() {
        let backend = MemoryBackend::new();
        backend.set("a", "pw-1").unwrap();
        backend.set("b", "pw-2").unwrap();
        backend.break_writes("a");
        backend.break_deletes("b");

        assert!(matches!(
            backend.set("a", "pw-3"),
            Err(SecretError::Store(_))
        ));
        assert!(matches!(backend.delete("b"), Err(SecretError::Store(_))));
        assert_eq!(backend.get("a").unwrap(), "pw-1");
        assert_eq!(backend.get("b").unwrap(), "pw-2");
        backend.delete("a").unwrap();
        backend.set("b", "pw-4").unwrap();
    }

    #[test]
    fn 上限を付けると_それより長いものは入らない() {
        let backend = MemoryBackend::with_item_limit(4);

        backend.set("a", "ああああ").unwrap();
        let result = backend.set("b", "あああああ");

        assert!(matches!(result, Err(SecretError::Store(_))));
        assert_eq!(backend.keys(), vec!["a".to_owned()]);
    }

    #[test]
    fn 上限は_utf16_の単位で数える() {
        // 絵文字 1 つは UTF-16 で 2 単位（Windows が数えるのはこちら）。
        let backend = MemoryBackend::with_item_limit(3);

        assert!(backend.set("a", "😀😀").is_err());
        backend.set("a", "😀a").unwrap();
    }

    #[test]
    fn debug_に値が出ない() {
        let backend = MemoryBackend::new();
        backend.set("a", "pw-1").unwrap();

        let shown = format!("{backend:?}");

        assert!(shown.contains("\"a\""));
        assert!(!shown.contains("pw-1"));
    }
}
