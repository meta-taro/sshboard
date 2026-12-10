//! Windows の生体認証（Windows Hello・`UserConsentVerifier`）。
//!
//! **Windows Hello は、指紋や顔のほかに PIN でも通ります**（OS の決まりで、こちらからは
//! 生体だけに絞れません）。

use windows::core::{factory, Error, HSTRING};
use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows_future::IAsyncOperation;

use super::BiometricAvailability;

pub(super) fn availability() -> BiometricAvailability {
    let checked = UserConsentVerifier::CheckAvailabilityAsync().and_then(|asked| asked.join());
    match checked {
        Ok(UserConsentVerifierAvailability::Available) => BiometricAvailability::Available,
        Ok(other) => BiometricAvailability::Unavailable {
            reason: unavailable_reason(other).to_owned(),
        },
        Err(error) => BiometricAvailability::Unavailable {
            reason: os_error(&error),
        },
    }
}

pub(super) fn confirm(reason: &str, parent_window: Option<isize>) -> Result<(), String> {
    if let BiometricAvailability::Unavailable { reason } = availability() {
        return Err(reason);
    }
    let answered = request(&HSTRING::from(reason), parent_window)
        .and_then(|asked| asked.join())
        .map_err(|error| os_error(&error))?;
    if answered == UserConsentVerificationResult::Verified {
        return Ok(());
    }
    Err(refused_reason(answered).to_owned())
}

/// 窓を出す。親の窓が分かっていれば、その前に出します。
fn request(
    message: &HSTRING,
    parent_window: Option<isize>,
) -> windows::core::Result<IAsyncOperation<UserConsentVerificationResult>> {
    let Some(handle) = parent_window else {
        return UserConsentVerifier::RequestVerificationAsync(message);
    };
    let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    // SAFETY: `handle` は呼び出し側が渡した窓の HWND です。
    // 無効でも OS がエラーを返すだけで、こちらのメモリには触りません。
    unsafe { interop.RequestVerificationForWindowAsync(HWND(handle as *mut _), message) }
}

fn os_error(error: &Error) -> String {
    format!("Windows Hello が答えませんでした: {}", error.message())
}

fn unavailable_reason(availability: UserConsentVerifierAvailability) -> &'static str {
    match availability {
        UserConsentVerifierAvailability::DeviceNotPresent => {
            "この PC には、Windows Hello で使える読み取り装置がありません"
        }
        UserConsentVerifierAvailability::NotConfiguredForUser => {
            "Windows Hello が設定されていません。Windows の「設定」→「アカウント」→「サインイン オプション」で設定してください"
        }
        UserConsentVerifierAvailability::DisabledByPolicy => {
            "Windows Hello が、この PC の管理者の決まりで止められています"
        }
        UserConsentVerifierAvailability::DeviceBusy => {
            "Windows Hello の装置が、いまほかで使われています。少し待って、もう一度試してください"
        }
        _ => "Windows Hello を、いま使えません",
    }
}

fn refused_reason(result: UserConsentVerificationResult) -> &'static str {
    match result {
        UserConsentVerificationResult::Canceled => "取り消されました",
        UserConsentVerificationResult::RetriesExhausted => {
            "続けて合わなかったので、Windows Hello が止めました。少し待って、もう一度試してください"
        }
        UserConsentVerificationResult::DeviceNotPresent => {
            "この PC には、Windows Hello で使える読み取り装置がありません"
        }
        UserConsentVerificationResult::NotConfiguredForUser => "Windows Hello が設定されていません",
        UserConsentVerificationResult::DisabledByPolicy => {
            "Windows Hello が、この PC の管理者の決まりで止められています"
        }
        UserConsentVerificationResult::DeviceBusy => {
            "Windows Hello の装置が、いまほかで使われています"
        }
        _ => "Windows Hello が通しませんでした",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 取り消しと_設定なしは_別の文になる() {
        assert_eq!(
            refused_reason(UserConsentVerificationResult::Canceled),
            "取り消されました"
        );
        assert!(
            unavailable_reason(UserConsentVerifierAvailability::NotConfiguredForUser)
                .contains("設定されていません")
        );
    }

    #[test]
    fn 知らない値でも_空の文を返さない() {
        assert!(!refused_reason(UserConsentVerificationResult(99)).is_empty());
        assert!(!unavailable_reason(UserConsentVerifierAvailability(99)).is_empty());
    }
}
