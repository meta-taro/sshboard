//! **出先の許可（6 桁）を、机の前で 1 回だけ登録する口**（2026-12-04・オーナーの決定）。
//!
//! 流れは 3 つ ——
//!
//! 1. ［出先の許可］を開くと、新しい種を作って **QR を画面に出す**（まだ保存しない）
//! 2. 人がスマホの認証アプリで QR を読み、**出た 6 桁を画面に打つ**
//! 3. 合えば OS の資格情報ストアへ保存し、実行体へ渡す（以後、出先で使える）
//!
//! **登録のあいだは、画面を撮らせません**（`capture_window`）。
//! QR に種が写っています。撮れれば、エージェントが自分で 6 桁を作れてしまいます ——
//! 伏せ字はエージェントの頼みで外せるので、**伏せ字では守りません。撮影そのものを断ります。**
//!
//! # 項目は用途ごとに 2 つ
//!
//! 6 桁は「人が答えた」ことしか言えず、何に答えたかは言えません。種が 1 つだと、
//! 走らせるために伝えた数字で、別の操作を登録できてしまいます。そこで
//! **走らせる許可**と**新しい操作の登録**を、別の種・別の保存名・別のアプリでの名前にします。
//! 人は認証アプリで 2 つを見分け、どちらの数字を読むかを自分で選びます。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sshboard_credentials::{OneTimeKey, SecretError, SecretStore, Verdict};
use sshboard_engine::{Engine, RemotePurpose};
use tauri::State;

use crate::screen_failure::ScreenFailure;

/// OS の資格情報ストアでの区分（ほかの口と同じ）。
const KEYRING_SERVICE: &str = "sshboard";

/// **6 桁の用途**（画面とやり取りする形）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// 登録済みの操作を走らせる許可。**前からある項目**で、保存名も名前も変えていません。
    Run,
    /// 新しい操作の登録。
    Register,
    /// **保存したパスワードを、AI が握っている端末へ打つ許可**（AI は中身を読みません）。
    Password,
}

/// 画面に並べる順。
pub const PURPOSES: [Purpose; 3] = [Purpose::Run, Purpose::Register, Purpose::Password];

impl Purpose {
    /// 種を置く名前。**中身はここ以外のどこにも書きません。**用途ごとに別です。
    pub fn key_reference(self) -> &'static str {
        match self {
            Purpose::Run => "remote-approval-key",
            Purpose::Register => "remote-register-key",
            Purpose::Password => "remote-password-key",
        }
    }

    /// 認証アプリに出る名前。**接続先は 1 文字も載せません。**
    ///
    /// 人はこの名前で用途を見分けます。どの言語の人にも同じ文字で出るように、
    /// 英数字だけにしています（画面にも同じ文字を出します）。
    pub fn app_label(self) -> &'static str {
        match self {
            Purpose::Run => "sshboard",
            Purpose::Register => "sshboard-register",
            Purpose::Password => "sshboard-password",
        }
    }

    fn for_engine(self) -> RemotePurpose {
        match self {
            Purpose::Run => RemotePurpose::Run,
            Purpose::Register => RemotePurpose::Register,
            Purpose::Password => RemotePurpose::Password,
        }
    }
}

/// **登録の最中か。**最中は画面を撮らせません（QR に種が写っているため）。
static REGISTERING: AtomicBool = AtomicBool::new(false);

/// 撮影の口が見る。**最中なら撮らない。**
pub fn registering() -> bool {
    REGISTERING.load(Ordering::SeqCst)
}

/// 登録の途中の種（まだ保存していないもの）と、その用途。
#[derive(Default)]
pub struct PendingRemoteKey(Mutex<Option<(Purpose, OneTimeKey)>>);

/// 画面に並べる 1 行。**登録されているかと、アプリでの名前だけ。**種は返しません。
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub purpose: Purpose,
    pub label: &'static str,
    pub paired: bool,
}

/// 画面に出すもの。**QR と、手で打つときの文字列。**
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSetup {
    /// どの用途の QR か。**画面はこれを QR より先に言います。**
    pub purpose: Purpose,
    /// 認証アプリに出る名前。
    pub label: &'static str,
    /// QR（SVG）。認証アプリのカメラで読みます。
    pub qr_svg: String,
    /// カメラが使えないときに手で打つ種（4 文字ずつ区切ったもの）。
    pub manual: String,
}

/// 認証アプリのカメラで読む QR（SVG）。描けなければ空です（手で打つ種は別に出します）。
pub fn qr_svg(link: &str) -> String {
    qrcode::QrCode::new(link.as_bytes())
        .map(|code| {
            code.render::<qrcode::render::svg::Color>()
                .min_dimensions(200, 200)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_default()
}

/// 手で打つ種を、4 文字ずつ区切る（読み違えにくくするため）。
pub fn in_groups_of_four(text: &str) -> String {
    text.as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 画面に出す QR と手打ちの文字列を作る。
pub fn setup_for(purpose: Purpose, key: &OneTimeKey) -> RemoteSetup {
    RemoteSetup {
        purpose,
        label: purpose.app_label(),
        qr_svg: qr_svg(&key.otpauth_uri(purpose.app_label())),
        manual: in_groups_of_four(&key.to_text()),
    }
}

/// 打たれた 6 桁が、登録の途中の種と合うか。
pub fn confirms(key: &OneTimeKey, typed: &str, unix_secs: u64) -> bool {
    matches!(key.check(typed, unix_secs, None), Verdict::Accepted { .. })
}

fn now_secs() -> Result<u64, ScreenFailure> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .map_err(|error| ScreenFailure::unmapped(error.to_string()))
}

/// 保存してある種を読む（起動時）。**無いのは普通**（まだ登録していない）。
pub fn load_saved(purpose: Purpose) -> Option<OneTimeKey> {
    match SecretStore::new(KEYRING_SERVICE).get(purpose.key_reference()) {
        Ok(text) => OneTimeKey::from_text(&text),
        Err(SecretError::NotFound { .. }) => None,
        Err(error) => {
            eprintln!(
                "[sshboard] 出先の許可の種（{}）を読めません: {error}",
                purpose.app_label()
            );
            None
        }
    }
}

/// 保存してある種を、用途ごとに実行体へ渡す（起動時）。
pub async fn restore_saved(engine: &Engine) {
    for purpose in PURPOSES {
        if let Some(key) = load_saved(purpose) {
            engine
                .set_remote_key_for(purpose.for_engine(), Some(key))
                .await;
        }
    }
}

/// 用途ごとに、登録されているか。
#[tauri::command]
pub async fn remote_status(engine: State<'_, Arc<Engine>>) -> Result<Vec<RemoteEntry>, String> {
    let mut entries = Vec::with_capacity(PURPOSES.len());
    for purpose in PURPOSES {
        entries.push(RemoteEntry {
            purpose,
            label: purpose.app_label(),
            paired: engine.remote_key_registered_for(purpose.for_engine()).await,
        });
    }
    Ok(entries)
}

/// 登録を始める。**新しい種を作って QR を返す**（まだ保存しない）。
#[tauri::command]
pub fn remote_begin(
    purpose: Purpose,
    pending: State<'_, PendingRemoteKey>,
) -> Result<RemoteSetup, ScreenFailure> {
    let key = OneTimeKey::generate();
    let setup = setup_for(purpose, &key);
    *pending
        .0
        .lock()
        .map_err(|error| ScreenFailure::unmapped(error.to_string()))? = Some((purpose, key));
    REGISTERING.store(true, Ordering::SeqCst);
    Ok(setup)
}

/// 認証アプリの 6 桁で登録を確かめ、**合えば保存して使い始める。**
#[tauri::command]
pub async fn remote_confirm(
    code: String,
    pending: State<'_, PendingRemoteKey>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    let (purpose, key) = pending
        .0
        .lock()
        .map_err(|error| ScreenFailure::unmapped(error.to_string()))?
        .clone()
        .ok_or_else(ScreenFailure::remote_not_started)?;
    if !confirms(&key, &code, now_secs()?) {
        return Err(ScreenFailure::remote_code_mismatch());
    }
    SecretStore::new(KEYRING_SERVICE)
        .put(purpose.key_reference(), &key.to_text())
        .map_err(ScreenFailure::from)?;
    engine
        .set_remote_key_for(purpose.for_engine(), Some(key))
        .await;
    finish(&pending);
    Ok(())
}

/// 登録をやめる（QR を閉じた）。**作った種は捨てます。**
#[tauri::command]
pub fn remote_cancel(pending: State<'_, PendingRemoteKey>) {
    finish(&pending);
}

/// その用途の登録を外す。**出先からは、その用途ではもう通らなくなります。**
/// もう片方の用途には触りません。
#[tauri::command]
pub async fn remote_remove(
    purpose: Purpose,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), ScreenFailure> {
    match SecretStore::new(KEYRING_SERVICE).delete(purpose.key_reference()) {
        Ok(()) | Err(SecretError::NotFound { .. }) => {}
        Err(error) => return Err(ScreenFailure::from(error)),
    }
    engine.set_remote_key_for(purpose.for_engine(), None).await;
    Ok(())
}

fn finish(pending: &PendingRemoteKey) {
    if let Ok(mut held) = pending.0.lock() {
        *held = None;
    }
    REGISTERING.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> OneTimeKey {
        OneTimeKey::from_bytes(b"12345678901234567890".to_vec())
    }

    #[test]
    fn the_setup_shows_a_qr_and_the_seed_in_groups_of_four() {
        let setup = setup_for(Purpose::Run, &key());
        assert!(setup.qr_svg.contains("<svg"), "QR が描けていない");
        assert_eq!(setup.manual, "GEZD GNBV GY3T QOJQ GEZD GNBV GY3T QOJQ");
    }

    #[test]
    fn the_password_purpose_has_its_own_entry_and_its_own_seed() {
        assert_eq!(Purpose::Password.app_label(), "sshboard-password");
        assert_eq!(Purpose::Password.key_reference(), "remote-password-key");
        let labels: std::collections::BTreeSet<_> =
            PURPOSES.iter().map(|purpose| purpose.app_label()).collect();
        let seeds: std::collections::BTreeSet<_> = PURPOSES
            .iter()
            .map(|purpose| purpose.key_reference())
            .collect();
        assert_eq!(labels.len(), 3, "認証アプリでの名前が重なっている");
        assert_eq!(seeds.len(), 3, "種の置き場所が重なっている");
        let named: Purpose = serde_json::from_str("\"password\"").expect("読めない");
        assert_eq!(named, Purpose::Password);
    }

    #[test]
    fn the_two_purposes_are_told_apart_in_the_authenticator_app() {
        // **人は認証アプリでの名前で、どちらの数字を読むかを選ぶ。**同じ名前では選べない。
        assert_eq!(
            Purpose::Run.app_label(),
            "sshboard",
            "前からある項目の名前を変えた（登録済みの人のアプリと食い違う）"
        );
        assert_ne!(Purpose::Run.app_label(), Purpose::Register.app_label());
        assert!(Purpose::Register.app_label().contains("register"));
        for purpose in PURPOSES {
            let setup = setup_for(purpose, &key());
            assert_eq!(setup.purpose, purpose);
            assert_eq!(setup.label, purpose.app_label());
            let link = key().otpauth_uri(purpose.app_label());
            assert!(
                link.starts_with(&format!("otpauth://totp/{}?", purpose.app_label())),
                "QR の中身に用途の名前が入っていない: {}",
                link.split("secret=").next().unwrap_or_default()
            );
        }
    }

    #[test]
    fn each_purpose_keeps_its_seed_under_its_own_name() {
        // **前からある種の置き場所は変えない**（登録済みの人が、そのまま走らせられる）。
        assert_eq!(Purpose::Run.key_reference(), "remote-approval-key");
        assert_ne!(
            Purpose::Run.key_reference(),
            Purpose::Register.key_reference()
        );
    }

    #[test]
    fn the_screen_names_a_purpose_in_lowercase() {
        let named: Purpose = serde_json::from_str("\"register\"").expect("読めない");
        assert_eq!(named, Purpose::Register);
        assert_eq!(serde_json::to_string(&Purpose::Run).unwrap(), "\"run\"");
        assert!(serde_json::from_str::<Purpose>("\"anything\"").is_err());
    }

    #[test]
    fn only_the_current_digits_confirm_the_registration() {
        let now = 1_234_567_890;
        assert!(confirms(&key(), "005924", now));
        assert!(!confirms(&key(), "123456", now));
    }

    #[test]
    fn the_screen_cannot_be_photographed_while_registering() {
        // **QR に種が写っている間は、撮影を断る。**
        let pending = PendingRemoteKey::default();
        *pending.0.lock().unwrap() = Some((Purpose::Register, key()));
        REGISTERING.store(true, Ordering::SeqCst);
        assert!(registering());

        finish(&pending);
        assert!(!registering(), "登録を終えたのに、撮影を断ったまま");
        assert!(pending.0.lock().unwrap().is_none(), "作った種が残っている");
    }
}
