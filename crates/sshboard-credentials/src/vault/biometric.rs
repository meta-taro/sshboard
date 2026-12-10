//! **OS の生体認証**（macOS の Touch ID / Windows Hello）。
//!
//! 入れ物（[`super::Vault`]）は [`BiometricCheck`] だけを知っています。OS を呼ぶ本物
//! （[`OsBiometric`]）は OS ごとの部品に分けてあり、テストでは偽物に差し替えます。
//!
//! **「通った」を作れるのは、人の画面に出る OS の窓だけです。**
//! 文字列や数字を渡して通す口は、ここにはありません。

#[cfg(target_os = "macos")]
#[path = "biometric/macos.rs"]
mod os;
#[cfg(windows)]
#[path = "biometric/windows.rs"]
mod os;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "biometric/unsupported.rs"]
mod os;

/// いま、この機械で生体認証を使えるか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BiometricAvailability {
    /// 使える。
    Available,
    /// 使えない。理由は人が読める文です。
    Unavailable { reason: String },
}

/// OS の生体認証。
pub trait BiometricCheck {
    /// いま使えるか。**窓は出しません。**
    fn availability(&self) -> BiometricAvailability;
    /// 人に確かめる（OS の窓が出ます）。通らなければ、理由（人が読める文）を返します。
    fn confirm(&self) -> Result<(), String>;
}

/// **本物。**OS の窓を出して、人に確かめます。
///
/// `confirm` は、人が窓に答えるまで戻りません。画面を描くスレッドからは呼ばないこと。
#[derive(Debug, Clone)]
pub struct OsBiometric {
    reason: String,
    parent_window: Option<isize>,
}

impl OsBiometric {
    /// `reason` は、OS の窓に出る「何のために聞いているか」です。
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            parent_window: None,
        }
    }

    /// OS の窓を、この窓（Windows の HWND）の前に出す。
    ///
    /// Windows では、これを渡さないと窓がほかの窓の後ろに出ることがあります。
    /// ほかの OS では使いません。
    #[must_use]
    pub fn with_parent_window(self, handle: isize) -> Self {
        Self {
            parent_window: Some(handle),
            ..self
        }
    }
}

impl BiometricCheck for OsBiometric {
    fn availability(&self) -> BiometricAvailability {
        os::availability()
    }

    fn confirm(&self) -> Result<(), String> {
        os::confirm(&self.reason, self.parent_window)
    }
}
