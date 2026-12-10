//! パスワード管理が断った理由。**秘密そのものをエラーに載せません。**

use crate::SecretError;

/// 解錠の手段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    /// OS の生体認証。
    Biometric,
    /// マスターパスワード。
    MasterPassword,
    /// 認証アプリの 6 桁。
    Totp,
}

impl std::fmt::Display for Factor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Factor::Biometric => "生体認証",
            Factor::MasterPassword => "マスターパスワード",
            Factor::Totp => "認証アプリの 6 桁",
        })
    }
}

/// 断った理由。
#[derive(Debug)]
pub enum VaultError {
    /// OS の資格情報ストアが答えない。
    Store(SecretError),
    /// 保存されているものが読めない形になっている。**中身は載せません。**
    Broken { what: &'static str },
    /// その id の項目が無い。
    NotFound { id: String },
    /// 入力が足りない・空。
    Invalid { reason: &'static str },
    /// 1 件に置ける長さを超えている。**超えたまま OS へ渡して、Windows でだけ落とさない。**
    TooLarge { what: &'static str, limit: usize },
    /// 認証アプリの登録が始まっていない（確かめる種が無い）。
    NoEnrollmentInProgress,
    /// 解錠されていない（または時間が過ぎて閉じた）。
    Locked,
    /// 解錠の手段が 1 つも選ばれていない。**黙って通しません。**
    NoFactorConfigured,
    /// 選ばれている手段の入力が渡されていない。
    FactorMissing(Factor),
    /// 手段を選ぼうとしたが、その準備（登録）がまだ。
    FactorNotReady(Factor),
    /// マスターパスワードが違う。
    WrongMasterPassword { attempts_left: u32 },
    /// マスターパスワードを変えるには、いまのものが要る。
    CurrentMasterPasswordRequired,
    /// 6 桁が違う。
    WrongCode { attempts_left: u32 },
    /// その 6 桁はもう使った。
    CodeAlreadyUsed,
    /// 生体認証が通らなかった。
    BiometricRefused { detail: String },
    /// この機械では、いま生体認証を使えない。**使えないまま通しません。**
    BiometricUnavailable { reason: String },
    /// 続けて違ったので、しばらく止めている。
    LockedOut { secs_left: u64 },
    /// 項目のパスワードを消せなかった。**目録には残してあります**（もう一度消せます）。
    PasswordDeleteFailed { id: String, source: SecretError },
    /// マスターパスワードのハッシュを作れなかった・読めなかった。
    Hash(String),
    /// OS が乱数を返さない。
    NoRandom,
}

impl From<SecretError> for VaultError {
    fn from(error: SecretError) -> Self {
        VaultError::Store(error)
    }
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Store(error) => write!(f, "{error}"),
            VaultError::Broken { what } => {
                write!(f, "保存されている{what}が読めない形になっています")
            }
            VaultError::NotFound { id } => write!(f, "`{id}` という項目はありません"),
            VaultError::Invalid { reason } => f.write_str(reason),
            VaultError::TooLarge { what, limit } => write!(
                f,
                "{what}が長すぎます。1 件に置けるのは {limit} 文字までです（Windows の資格情報マネージャーの上限に合わせています）。短くしてください"
            ),
            VaultError::NoEnrollmentInProgress => f.write_str(
                "認証アプリの登録が始まっていません。登録をはじめからやり直してください",
            ),
            VaultError::Locked => {
                f.write_str("解錠されていません。解錠してから、もう一度開いてください")
            }
            VaultError::NoFactorConfigured => f.write_str(
                "解錠の手段が 1 つも選ばれていません。生体認証・マスターパスワード・認証アプリの 6 桁から、少なくとも 1 つを選んでください",
            ),
            VaultError::FactorMissing(factor) => write!(f, "{factor}が入力されていません"),
            VaultError::FactorNotReady(factor) => {
                write!(f, "{factor}はまだ登録されていません。先に登録してください")
            }
            VaultError::WrongMasterPassword { attempts_left } => write!(
                f,
                "マスターパスワードが違います（あと {attempts_left} 回でしばらく止まります）"
            ),
            VaultError::CurrentMasterPasswordRequired => {
                f.write_str("マスターパスワードを変えるには、いまのマスターパスワードが要ります")
            }
            VaultError::WrongCode { attempts_left } => write!(
                f,
                "6 桁が合いません（あと {attempts_left} 回でしばらく止まります）"
            ),
            VaultError::CodeAlreadyUsed => f.write_str(
                "その 6 桁はもう使われました。認証アプリの数字が変わるのを待って、新しい 6 桁を打ってください",
            ),
            VaultError::BiometricRefused { detail } => {
                write!(f, "生体認証が通りませんでした: {detail}")
            }
            VaultError::BiometricUnavailable { reason } => {
                write!(f, "いま生体認証を使えません: {reason}")
            }
            VaultError::LockedOut { secs_left } => write!(
                f,
                "続けて違ったので、解錠を止めています。あと {secs_left} 秒待ってください"
            ),
            VaultError::PasswordDeleteFailed { id, source } => write!(
                f,
                "`{id}` のパスワードを消せませんでした（項目は残してあります）: {source}"
            ),
            VaultError::Hash(detail) => {
                write!(f, "マスターパスワードのハッシュを扱えませんでした: {detail}")
            }
            VaultError::NoRandom => f.write_str("OS の乱数が取れません"),
        }
    }
}

impl std::error::Error for VaultError {}
