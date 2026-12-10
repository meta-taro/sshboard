//! macOS の生体認証（LocalAuthentication の `LAContext`）。
//!
//! 方針は「生体認証だけ」（`deviceOwnerAuthenticationWithBiometrics`）です。
//! Mac のログインパスワードでの代わりは受け付けません —— それを通すと、
//! 「生体認証」を選んだ人の設定が、パスワード 1 つで開くものになります。

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAError, LAPolicy};

use super::BiometricAvailability;

const POLICY: LAPolicy = LAPolicy::DeviceOwnerAuthenticationWithBiometrics;
/// 窓を出したまま待つ長さ。過ぎたら窓を閉じて、通らなかったことにします。
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) fn availability() -> BiometricAvailability {
    // SAFETY: `LAContext` は引数なしで作れ、どのスレッドからでも使えます。
    let context = unsafe { LAContext::new() };
    // SAFETY: 方針の値は OS が定めた定数です。窓は出ません。
    match unsafe { context.canEvaluatePolicy_error(POLICY) } {
        Ok(()) => BiometricAvailability::Available,
        Err(error) => BiometricAvailability::Unavailable {
            reason: reason_of(Some(error.code())),
        },
    }
}

pub(super) fn confirm(reason: &str, _parent_window: Option<isize>) -> Result<(), String> {
    if let BiometricAvailability::Unavailable { reason } = availability() {
        return Err(reason);
    }
    // SAFETY: `LAContext` は引数なしで作れ、どのスレッドからでも使えます。
    let context = unsafe { LAContext::new() };
    // 「パスワードを入力」のボタンを出さない（空の題にすると隠れます）。
    // SAFETY: 渡すのは、呼び出しのあいだ生きている文字列です。
    unsafe { context.setLocalizedFallbackTitle(Some(&NSString::new())) };

    let (answered, answer) = mpsc::channel::<Result<(), Option<isize>>>();
    let reply = RcBlock::new(move |passed: Bool, error: *mut NSError| {
        let outcome = if passed.as_bool() {
            Ok(())
        } else {
            // SAFETY: OS が渡す `error` は、この呼び出しのあいだ有効か、null です。
            Err(unsafe { error.as_ref() }.map(NSError::code))
        };
        // 待つ側が時間切れで去っていたら、答えは捨てます（通したことにはなりません）。
        let _ = answered.send(outcome);
    });
    // SAFETY: 返事のブロックが抱えるのは送り口（`Send`）だけなので、
    // OS が別のスレッドから呼んでも安全です。文字列は呼び出しのあいだ生きています。
    unsafe {
        context.evaluatePolicy_localizedReason_reply(POLICY, &NSString::from_str(reason), &reply);
    }

    match answer.recv_timeout(PROMPT_TIMEOUT) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(code)) => Err(reason_of(code)),
        Err(_) => {
            // SAFETY: 出したままの窓を閉じるだけです。
            unsafe { context.invalidate() };
            Err("時間内に答えが無かったので、窓を閉じました".to_owned())
        }
    }
}

/// OS が返した理由（`LAError` の番号）を、人が読める文にする。
fn reason_of(code: Option<isize>) -> String {
    let Some(code) = code else {
        return "OS が理由を返しませんでした".to_owned();
    };
    let known = match LAError(code) {
        LAError::AuthenticationFailed => "指紋が合いませんでした",
        LAError::UserCancel => "取り消されました",
        LAError::UserFallback => {
            "生体認証の代わりの入力が選ばれました（ここでは生体認証だけを受け付けます）"
        }
        LAError::SystemCancel => "OS が窓を閉じました（ほかのアプリが前に出た・画面が閉じた など）",
        LAError::PasscodeNotSet => "この Mac にログインパスワードが設定されていません",
        LAError::BiometryNotAvailable => {
            "この Mac では、いま Touch ID を使えません（付いていない・ふたを閉じている など）"
        }
        LAError::BiometryNotEnrolled => {
            "Touch ID に指紋が登録されていません。「システム設定」で登録してください"
        }
        LAError::BiometryLockout => {
            "続けて合わなかったので、Touch ID が止まっています。Mac のパスワードで画面のロックを外してから、もう一度試してください"
        }
        LAError::AppCancel | LAError::InvalidContext => "窓が閉じられました",
        LAError::NotInteractive => "いまは OS の窓を出せません",
        LAError::BiometryNotPaired | LAError::BiometryDisconnected => {
            "Touch ID の付いたキーボードがつながっていません"
        }
        _ => return format!("OS が生体認証を断りました（番号 {code}）"),
    };
    known.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 取り消しと_登録なしは_別の文になる() {
        let cancelled = reason_of(Some(LAError::UserCancel.0));
        let not_enrolled = reason_of(Some(LAError::BiometryNotEnrolled.0));

        assert_eq!(cancelled, "取り消されました");
        assert!(not_enrolled.contains("登録されていません"));
    }

    #[test]
    fn 知らない番号でも_空の文を返さない() {
        assert!(reason_of(Some(-9999)).contains("-9999"));
        assert!(!reason_of(None).is_empty());
    }
}
