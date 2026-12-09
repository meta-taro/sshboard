//! マスターパスワード。**置くのは argon2id のハッシュ（PHC 文字列）だけ**です。

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{Error, PasswordHasher, PasswordVerifier};
use argon2::Argon2;

use super::VaultError;

/// ハッシュを作る（塩は OS の乱数から。強さは argon2 の既定 —— argon2id v19）。
pub(super) fn hash(password: &str) -> Result<String, VaultError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hashed| hashed.to_string())
        .map_err(|error| VaultError::Hash(error.to_string()))
}

/// 打たれたものが、保存されたハッシュに合うか。
///
/// **「合わない」と「ハッシュが読めない」を分けます**（後者を、打ち間違いに数えない）。
pub(super) fn matches(password: &str, stored_hash: &str) -> Result<bool, VaultError> {
    let parsed =
        PasswordHash::new(stored_hash).map_err(|error| VaultError::Hash(error.to_string()))?;
    match Argon2::default().verify_password(password.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(Error::PasswordInvalid) => Ok(false),
        Err(error) => Err(VaultError::Hash(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ハッシュは_argon2id_で_元の文字を含まない() {
        let stored = hash("correct horse").unwrap();

        assert!(stored.starts_with("$argon2id$"));
        assert!(!stored.contains("correct horse"));
    }

    #[test]
    fn 同じものは合い_違うものは合わない() {
        let stored = hash("correct horse").unwrap();

        assert!(matches("correct horse", &stored).unwrap());
        assert!(!matches("wrong horse", &stored).unwrap());
    }

    #[test]
    fn 同じパスワードでも_塩が違うのでハッシュは毎回違う() {
        assert_ne!(
            hash("correct horse").unwrap(),
            hash("correct horse").unwrap()
        );
    }

    #[test]
    fn 壊れたハッシュは_合わないではなくエラーにする() {
        assert!(matches!(
            matches("correct horse", "こわれている"),
            Err(VaultError::Hash(_))
        ));
    }
}
