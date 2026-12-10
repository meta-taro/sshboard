//! 生体認証の口が無い OS。**使えないと答え、通しません。**

use super::BiometricAvailability;

const REASON: &str = "この OS では、生体認証を使えません";

pub(super) fn availability() -> BiometricAvailability {
    BiometricAvailability::Unavailable {
        reason: REASON.to_owned(),
    }
}

pub(super) fn confirm(_reason: &str, _parent_window: Option<isize>) -> Result<(), String> {
    Err(REASON.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 口が無い_os_では_使えないと答え_通さない() {
        assert!(matches!(
            availability(),
            BiometricAvailability::Unavailable { .. }
        ));
        assert!(confirm("パスワード管理を開く", None).is_err());
    }
}
