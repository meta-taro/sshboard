//! OS の資格情報ストアに置いてある**名前を並べる**口。**値は読みません。**
//!
//! `keyring` には並べる口が無いので、OS の口を直接呼びます。
//! 名前の付け方は `keyring` と揃えています（揃っていないと、置いたものが見つかりません）。
//!
//! | OS | 口 | `keyring` の名前の付け方 |
//! |---|---|---|
//! | macOS | `SecItemCopyMatching`（属性だけを返させる） | 区分名＝サービス・名前＝アカウント |
//! | Windows | `CredEnumerateW` | 宛先名が `<名前>.<区分名>` |
//! | ほか | なし | [`SecretError::Unsupported`] |

use crate::SecretError;

/// 区分 `service` に置いてある名前のうち、`prefix` で始まるもの。
pub(crate) fn names_with_prefix(service: &str, prefix: &str) -> Result<Vec<String>, SecretError> {
    os::names_with_prefix(service, prefix)
}

#[cfg(target_os = "macos")]
mod os {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit, SearchResult};

    use crate::SecretError;

    /// 1 件も無いときに OS が返す番号（`errSecItemNotFound`）。
    const ITEM_NOT_FOUND: i32 = -25300;
    /// 返ってくる属性のうち、アカウント名の鍵（`kSecAttrAccount`）。
    const ACCOUNT_ATTRIBUTE: &str = "acct";

    pub(super) fn names_with_prefix(
        service: &str,
        prefix: &str,
    ) -> Result<Vec<String>, SecretError> {
        // **属性だけを返させる**（`load_data` は付けない）。値は読みません。
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(service)
            .limit(Limit::All)
            .load_attributes(true)
            .search();
        let items = match found {
            Ok(items) => items,
            Err(error) if error.code() == ITEM_NOT_FOUND => return Ok(Vec::new()),
            Err(error) => return Err(SecretError::Store(error.to_string())),
        };
        Ok(items
            .iter()
            .filter_map(account_of)
            .filter(|name| name.starts_with(prefix))
            .collect())
    }

    fn account_of(item: &SearchResult) -> Option<String> {
        item.simplify_dict()?.remove(ACCOUNT_ATTRIBUTE)
    }
}

#[cfg(windows)]
mod os {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CredEnumerateW, CredFree, CREDENTIALW, CRED_TYPE_GENERIC,
    };

    use crate::SecretError;

    pub(super) fn names_with_prefix(
        service: &str,
        prefix: &str,
    ) -> Result<Vec<String>, SecretError> {
        // `CredEnumerateW` の絞り込みは「頭＋`*`」の形だけです。区分名（うしろ）は、こちらで見ます。
        let filter = HSTRING::from(format!("{prefix}*"));
        let suffix = format!(".{service}");
        let mut count = 0u32;
        let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `count` と `list` は、この呼び出しのあいだ生きている書き込み先です。
        let listed = unsafe { CredEnumerateW(&filter, None, &mut count, &mut list) };
        match listed {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(Vec::new()),
            Err(error) => return Err(SecretError::Store(error.to_string())),
        }
        // SAFETY: 成功したとき、`list` は `count` 個の、有効な資格情報への指し先を持ちます。
        let names = unsafe { std::slice::from_raw_parts(list, count as usize) }
            .iter()
            // SAFETY: 並びの中身は、`CredFree` するまで有効です。
            .filter_map(|credential| unsafe { generic_target(&**credential) })
            .filter_map(|target| target.strip_suffix(&suffix).map(str::to_owned))
            .filter(|name| name.starts_with(prefix))
            .collect();
        // SAFETY: `list` は `CredEnumerateW` が確保したもので、ここで 1 度だけ返します。
        unsafe { CredFree(list.cast()) };
        Ok(names)
    }

    /// 汎用の資格情報の宛先名。**ほかの種類（ドメインのパスワードなど）は見ません。**
    ///
    /// # Safety
    ///
    /// `credential.TargetName` が、空か、NUL で終わる有効な文字列を指していること。
    unsafe fn generic_target(credential: &CREDENTIALW) -> Option<String> {
        if credential.Type != CRED_TYPE_GENERIC || credential.TargetName.is_null() {
            return None;
        }
        // SAFETY: 呼び出し側の約束どおり、NUL で終わる有効な文字列です。
        unsafe { credential.TargetName.to_string() }.ok()
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use crate::SecretError;

    pub(super) fn names_with_prefix(
        _service: &str,
        _prefix: &str,
    ) -> Result<Vec<String>, SecretError> {
        Err(SecretError::Unsupported)
    }
}
