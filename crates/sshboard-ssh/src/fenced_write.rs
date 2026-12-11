//! AI がファイルを 1 つ上げるときの置き方。**人の書き込みはここを通りません。**
//!
//! 囲いを確かめてから書くまでのあいだに、サーバーの上で名前が入れ替わることがあります
//! （別の利用者・配備の道具・走っている処理）。宛先の名前を開いて書くと、その一瞬に
//! 差し込まれたリンクを辿って、囲いの外へ書きます。SFTP には「リンクなら開かない」が
//! 無いので、**宛先の名前を開かずに済む順番**にします。
//!
//! 1. 同じディレクトリに、**新しい名前で・無いときだけ**仮のファイルを作る
//!    （在る名前は、リンクでも辿らずに失敗する）
//! 2. 仮のファイルが本当に囲いの中にできたかを、サーバーに解かせて確かめる
//!    （親がリンクへ差し替わっていたら、ここで分かる。中身はまだ 1 バイトも書いていない）
//! 3. 中身を書き、もう一度確かめる
//! 4. 仮の名前を、本来の名前へ移す（**移すのは名前で、リンクの先ではない**）
//!
//! それでも残る隙間は `docs/decisions.md` の「AI が書ける場所」に書いてあります。

use std::sync::atomic::{AtomicU64, Ordering};

use russh_sftp::client::fs::File;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use sshboard_band::Actor;
use tokio::io::AsyncWriteExt;

use crate::session::{
    parent_of, real_verdict, sftp_failure, write_failure, SshError, SshSession, WriteStep,
};
use crate::write_scope::{Refusal, WriteScope};

/// 権限のうち、写すのはここまで（種別のビットは写さない）。
pub(crate) const MODE_BITS: u32 = 0o7777;

/// 宛先の名前に、いま何が在るか。
enum Existing {
    Absent,
    /// 普通のファイル。**入れ替えるとき、権限を引き継ぎます。**
    File {
        mode: Option<u32>,
    },
    /// FIFO や装置など。入れ替えると別の物になるので、その場で書きます。
    Special,
}

/// 仮のファイルと、それを置く先。
struct Staging<'a> {
    temp: &'a str,
    path: &'a str,
    existing: &'a Existing,
}

impl SshSession {
    /// AI の書き込み。**囲いとリンクは、呼ぶ側が確かめ終えています。**
    pub(crate) async fn upload_fenced(
        &self,
        sftp: &SftpSession,
        path: &str,
        bytes: &[u8],
    ) -> Result<u64, SshError> {
        let scope = self.write_scope();
        let existing = existing_at(sftp, path).await?;
        if matches!(existing, Existing::Special) {
            return write_in_place(sftp, &scope, path, bytes).await;
        }

        let temp = sibling_name(path, "tmp");
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let file = match sftp.open_with_flags(temp.as_str(), flags).await {
            Ok(file) => file,
            // ディレクトリには作れないが、ファイルには書ける（設定ファイルによくある形）。
            Err(error) if is_denied(&error) && matches!(existing, Existing::File { .. }) => {
                return write_in_place(sftp, &scope, path, bytes).await;
            }
            Err(error) => return Err(write_failure(sftp, path, error).await),
        };

        let staging = Staging {
            temp: &temp,
            path,
            existing: &existing,
        };
        let placed = self
            .fill_and_place(sftp, &scope, file, &staging, bytes)
            .await;
        if placed.is_err() {
            // **断ったのに、仮のファイルを残さない。**親が差し替わっていると、この名前は
            // もう元の場所を指さず、消せないことがある。返すのは元の断りのままにします
            // （そのとき仮のファイルは囲いの中に残り、外には何も残らない）。
            let _ = sftp.remove_file(temp.as_str()).await;
        }
        placed.map(|()| bytes.len() as u64)
    }

    async fn fill_and_place(
        &self,
        sftp: &SftpSession,
        scope: &WriteScope,
        mut file: File,
        staging: &Staging<'_>,
        bytes: &[u8],
    ) -> Result<(), SshError> {
        let Staging {
            temp,
            path,
            existing,
        } = *staging;
        // 仮のファイルは、いま作ったばかりの本物のファイル。**それがどこにできたか**を
        // サーバーに解かせる。親がリンクへ差し替わっていれば、囲いの外と出る。
        real_verdict(sftp, scope, temp, true, false).await?;

        if let Existing::File { mode: Some(mode) } = existing {
            let mut attrs = FileAttributes::empty();
            attrs.permissions = Some(mode & MODE_BITS);
            file.set_metadata(attrs)
                .await
                .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
        }
        file.write_all(bytes)
            .await
            .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
        file.shutdown()
            .await
            .map_err(|error| SshError::Command(format!("{path}: {error}")))?;

        // 書いているあいだに動いたものを、移す直前にもう一度見る。
        real_verdict(sftp, scope, temp, true, false).await?;
        existing_at(sftp, path).await?;
        self.reached(Actor::Ai, WriteStep::Staged).await;

        place(sftp, temp, path).await
    }
}

/// 宛先の名前を、**辿らずに**見る。リンクとディレクトリは、ここで断ります。
async fn existing_at(sftp: &SftpSession, path: &str) -> Result<Existing, SshError> {
    match sftp.symlink_metadata(path).await {
        Ok(meta) if meta.is_symlink() => Err(SshError::WriteRefused(Refusal::Symlink)),
        Ok(meta) if meta.is_dir() => Err(SshError::IsDirectory(path.to_owned())),
        Ok(meta) if meta.is_regular() => Ok(Existing::File {
            mode: meta.permissions,
        }),
        Ok(_) => Ok(Existing::Special),
        Err(error) => match sftp_failure(path, error) {
            SshError::NoSuchPath(_) => Ok(Existing::Absent),
            other => Err(other),
        },
    }
}

/// 仮の名前を、本来の名前へ移す。**宛先の名前を開かない** —— 移るのは名前だけです。
///
/// 素の改名は、OpenSSH では在る名前を潰さずに失敗します。在るのが普通のファイルなら
/// 入れ替えへ回り、リンクなら断ります（確かめたあとに差し込まれたもの）。
pub(crate) async fn place(sftp: &SftpSession, temp: &str, path: &str) -> Result<(), SshError> {
    let Err(refused) = sftp.rename(temp, path).await else {
        return Ok(());
    };
    match sftp.symlink_metadata(path).await {
        Ok(meta) if meta.is_symlink() => Err(SshError::WriteRefused(Refusal::Symlink)),
        Ok(meta) if meta.is_dir() => Err(SshError::IsDirectory(path.to_owned())),
        Ok(_) => swap_in(sftp, temp, path).await,
        Err(_) => Err(write_failure(sftp, path, refused).await),
    }
}

/// 在るファイルを入れ替える：古い物を脇へ移し、新しい物を入れ、古い物を消す。
///
/// 3 つとも名前に働くので、途中でリンクへ差し替わっても、動くのはそのリンクだけです。
/// **1 回では済まないので、あいだの一瞬は、その名前に何も無い時があります。**
async fn swap_in(sftp: &SftpSession, temp: &str, path: &str) -> Result<(), SshError> {
    let aside = sibling_name(path, "old");
    if let Err(error) = sftp.rename(path, aside.as_str()).await {
        return Err(write_failure(sftp, path, error).await);
    }
    if let Err(error) = sftp.rename(temp, path).await {
        // 新しい物を入れられなかった。**古い物を元の名前へ戻します。**
        return Err(match sftp.rename(aside.as_str(), path).await {
            Ok(()) => write_failure(sftp, path, error).await,
            Err(_) => SshError::Command(format!(
                "{path}: {error}。書けず、元へも戻せませんでした。\
                 元の中身は {aside} に在ります"
            )),
        });
    }
    sftp.remove_file(aside.as_str()).await.map_err(|error| {
        SshError::Command(format!(
            "{path} は書けましたが、古い中身を消せませんでした（{aside} に残っています）: {error}"
        ))
    })
}

/// 仮の名前を作れない所で、在るファイルへその場で書く。
///
/// 開くときに名前を辿るので、**開いたあと・1 バイトも変える前に**、その名前がリンクで
/// ないことと、解いた先が囲いの中であることを確かめ直します（開くときには切り詰めない）。
/// 開く一瞬だけリンクへ差し替えて、すぐ戻されると、ここでは見抜けません。
async fn write_in_place(
    sftp: &SftpSession,
    scope: &WriteScope,
    path: &str,
    bytes: &[u8],
) -> Result<u64, SshError> {
    let mut file = match sftp.open_with_flags(path, OpenFlags::WRITE).await {
        Ok(file) => file,
        Err(error) => return Err(write_failure(sftp, path, error).await),
    };
    real_verdict(sftp, scope, path, true, false).await?;

    let mut emptied = FileAttributes::empty();
    emptied.size = Some(0);
    file.set_metadata(emptied)
        .await
        .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
    file.write_all(bytes)
        .await
        .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
    file.shutdown()
        .await
        .map_err(|error| SshError::Command(format!("{path}: {error}")))?;
    Ok(bytes.len() as u64)
}

pub(crate) fn is_denied(error: &russh_sftp::client::error::Error) -> bool {
    matches!(
        error,
        russh_sftp::client::error::Error::Status(status)
            if status.status_code == StatusCode::PermissionDenied
    )
}

/// 同じディレクトリの、まだ無い名前（`.sshboard-<16 桁>.<tag>`）。
///
/// **守りは「無いときだけ作る」のほうです。**名前が当てられても、在る名前は開きません。
/// 散らすのは、ぶつからないためです。
pub(crate) fn sibling_name(path: &str, tag: &str) -> String {
    use std::hash::{BuildHasher, Hasher};

    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    // `RandomState` は、OS から取った乱数を種に持つ（依存を足さずに済ませる）。
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(nanos);
    hasher.write_u64(SERIAL.fetch_add(1, Ordering::Relaxed));

    let parent = parent_of(path);
    let dir = parent.trim_end_matches('/');
    format!("{dir}/.sshboard-{:016x}.{tag}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::sibling_name;

    #[test]
    fn a_temporary_name_sits_beside_the_target_and_differs_every_time() {
        let first = sibling_name("/srv/app/conf/app.yml", "tmp");
        let second = sibling_name("/srv/app/conf/app.yml", "tmp");

        assert!(first.starts_with("/srv/app/conf/.sshboard-"), "{first}");
        assert!(first.ends_with(".tmp"), "{first}");
        assert_ne!(first, second, "同じ名前を 2 回出している");
    }

    #[test]
    fn a_temporary_name_for_a_file_at_the_top_stays_at_the_top() {
        let name = sibling_name("/app.yml", "old");

        assert!(name.starts_with("/.sshboard-"), "{name}");
        assert_eq!(name.matches('/').count(), 1, "{name}");
    }
}
