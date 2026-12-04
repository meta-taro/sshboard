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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use sshboard_credentials::{OneTimeKey, SecretError, SecretStore, Verdict};
use sshboard_engine::Engine;
use tauri::State;

/// OS の資格情報ストアでの区分（ほかの口と同じ）。
const KEYRING_SERVICE: &str = "sshboard";
/// 種を置く名前。**中身はここ以外のどこにも書きません。**
const KEY_REFERENCE: &str = "remote-approval-key";
/// 認証アプリに出る名前。**接続先は 1 文字も載せません。**
const APP_LABEL: &str = "sshboard";

/// **登録の最中か。**最中は画面を撮らせません（QR に種が写っているため）。
static REGISTERING: AtomicBool = AtomicBool::new(false);

/// 撮影の口が見る。**最中なら撮らない。**
pub fn registering() -> bool {
    REGISTERING.load(Ordering::SeqCst)
}

/// 登録の途中の種（まだ保存していないもの）。
#[derive(Default)]
pub struct PendingRemoteKey(Mutex<Option<OneTimeKey>>);

/// 画面に出すもの。**QR と、手で打つときの文字列。**
#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSetup {
    /// QR（SVG）。認証アプリのカメラで読みます。
    pub qr_svg: String,
    /// カメラが使えないときに手で打つ種（4 文字ずつ区切ったもの）。
    pub manual: String,
}

/// 画面に出す QR と手打ちの文字列を作る。
pub fn setup_for(key: &OneTimeKey) -> RemoteSetup {
    let link = key.otpauth_uri(APP_LABEL);
    let qr_svg = qrcode::QrCode::new(link.as_bytes())
        .map(|code| {
            code.render::<qrcode::render::svg::Color>()
                .min_dimensions(200, 200)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_default();
    let text = key.to_text();
    let manual = text
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    RemoteSetup { qr_svg, manual }
}

/// 打たれた 6 桁が、登録の途中の種と合うか。
pub fn confirms(key: &OneTimeKey, typed: &str, unix_secs: u64) -> bool {
    matches!(key.check(typed, unix_secs, None), Verdict::Accepted { .. })
}

fn now_secs() -> Result<u64, String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .map_err(|error| error.to_string())
}

/// 保存してある種を読む（起動時）。**無いのは普通**（まだ登録していない）。
pub fn load_saved() -> Option<OneTimeKey> {
    match SecretStore::new(KEYRING_SERVICE).get(KEY_REFERENCE) {
        Ok(text) => OneTimeKey::from_text(&text),
        Err(SecretError::NotFound { .. }) => None,
        Err(error) => {
            eprintln!("[sshboard] 出先の許可の種を読めません: {error}");
            None
        }
    }
}

/// 登録されているか。
#[tauri::command]
pub async fn remote_status(engine: State<'_, Arc<Engine>>) -> Result<bool, String> {
    Ok(engine.remote_key_registered().await)
}

/// 登録を始める。**新しい種を作って QR を返す**（まだ保存しない）。
#[tauri::command]
pub fn remote_begin(pending: State<'_, PendingRemoteKey>) -> Result<RemoteSetup, String> {
    let key = OneTimeKey::generate();
    let setup = setup_for(&key);
    *pending.0.lock().map_err(|error| error.to_string())? = Some(key);
    REGISTERING.store(true, Ordering::SeqCst);
    Ok(setup)
}

/// 認証アプリの 6 桁で登録を確かめ、**合えば保存して使い始める。**
#[tauri::command]
pub async fn remote_confirm(
    code: String,
    pending: State<'_, PendingRemoteKey>,
    engine: State<'_, Arc<Engine>>,
) -> Result<(), String> {
    let key = pending
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone()
        .ok_or("登録を始めていません。もう一度［出先の許可］を開いてください")?;
    if !confirms(&key, &code, now_secs()?) {
        return Err("6 桁が合いません。認証アプリに出ている、いまの数字を打ってください".into());
    }
    SecretStore::new(KEYRING_SERVICE)
        .put(KEY_REFERENCE, &key.to_text())
        .map_err(|error| error.to_string())?;
    engine.set_remote_key(Some(key)).await;
    finish(&pending);
    Ok(())
}

/// 登録をやめる（QR を閉じた）。**作った種は捨てます。**
#[tauri::command]
pub fn remote_cancel(pending: State<'_, PendingRemoteKey>) {
    finish(&pending);
}

/// 登録を外す。**出先からは、もう許可できなくなります。**
#[tauri::command]
pub async fn remote_remove(engine: State<'_, Arc<Engine>>) -> Result<(), String> {
    match SecretStore::new(KEYRING_SERVICE).delete(KEY_REFERENCE) {
        Ok(()) | Err(SecretError::NotFound { .. }) => {}
        Err(error) => return Err(error.to_string()),
    }
    engine.set_remote_key(None).await;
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
        let setup = setup_for(&key());
        assert!(setup.qr_svg.contains("<svg"), "QR が描けていない");
        assert_eq!(setup.manual, "GEZD GNBV GY3T QOJQ GEZD GNBV GY3T QOJQ");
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
        *pending.0.lock().unwrap() = Some(key());
        REGISTERING.store(true, Ordering::SeqCst);
        assert!(registering());

        finish(&pending);
        assert!(!registering(), "登録を終えたのに、撮影を断ったまま");
        assert!(pending.0.lock().unwrap().is_none(), "作った種が残っている");
    }
}
