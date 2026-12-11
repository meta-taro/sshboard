//! 人の画面の転送：**進み具合を知らせ、途中で取り消せる**上げ方と落とし方。
//!
//! AI の口（`upload_file` / `upload_bytes`）は、ここを通りません。挙動も文も変えていません。
//! ここは**画面の人だけ**が使い、書き込みの囲いは掛かりません。
//!
//! 同じ 1 本の SSH の上で動きます（裏で別のセッションを張りません）。
//!
//! ## 途中までのファイルを、本来の名前に残さない
//!
//! - 上げる：サーバーの側で、仮の名前へ書いてから移します（`sshboard-ssh` の仕事）
//! - 落とす：手元の同じフォルダの仮の名前へ書き、**全部届いてから**本来の名前へ移します。
//!   取り消し・失敗のときは、仮のファイルを消します。上書きを選んでいても、
//!   手元に在ったファイルは、全部届くまで元のままです

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sshboard_band::Actor;
use sshboard_ssh::{MoveError, Moved, TransferWatch};

use super::{check_destination, Engine, OnConflict};
use crate::error::EngineError;
use crate::transfers::{Direction, Outcome};

/// 取り消したときに、転送の控えへ残す理由。
const WHY_CANCELLED: &str = "人が取り消しました";

impl Engine {
    /// 手元のファイルを 1 つ、読みながら上げる。**中身をメモリへ載せません。**
    pub async fn upload_file_watched(
        &self,
        local: &Path,
        remote: &str,
        watch: &TransferWatch,
    ) -> Result<Moved, EngineError> {
        let mut file = tokio::fs::File::open(local)
            .await
            .map_err(|error| local_failure(local, &error))?;
        let total = file
            .metadata()
            .await
            .map_err(|error| local_failure(local, &error))?
            .len();
        let session = self.session().await?;

        let moved = session
            .upload_from(remote, &mut file, total, watch)
            .await
            .map_err(|error| engine_failure(local, error));
        self.note_watched(Direction::Up, remote, &moved).await;
        moved
    }

    /// サーバーのファイルを 1 つ、手元へ落とす。**中身をメモリへ載せません。**
    ///
    /// 手元に在るものを黙って上書きしないのは、丸ごと落とす口（[`Engine::download_file`]）と同じです。
    pub async fn download_file_watched(
        &self,
        remote: &str,
        local: &Path,
        on_conflict: OnConflict,
        watch: &TransferWatch,
    ) -> Result<Moved, EngineError> {
        // **サーバーへ行く前に落とし先を確かめる**（断ったのに帯へ 1 行出た、を起こさない）。
        check_destination(local, on_conflict)?;
        let session = self.session().await?;

        let part = part_path(local);
        let moved = self
            .download_through(&session, remote, local, &part, on_conflict, watch)
            .await;
        if !matches!(moved, Ok(Moved::All(_))) {
            // 取り消し・失敗。**仮のファイルを残さない。**まだ作っていなければ、消すものは無い。
            let _ = tokio::fs::remove_file(&part).await;
        }
        // 落とせなかったことは、今までも控えていません（控えるのは、動いたものと取り消し）。
        if moved.is_ok() {
            self.note_watched(Direction::Down, remote, &moved).await;
        }
        moved
    }

    async fn download_through(
        &self,
        session: &sshboard_ssh::SshSession,
        remote: &str,
        local: &Path,
        part: &Path,
        on_conflict: OnConflict,
        watch: &TransferWatch,
    ) -> Result<Moved, EngineError> {
        use tokio::io::AsyncWriteExt;

        if watch.is_cancelled() {
            return Ok(Moved::Cancelled);
        }
        // **無いときだけ作る。**在る名前を開いて、人のファイルを空にしない。
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(part)
            .await
            .map_err(|error| local_failure(local, &error))?;
        let moved = session
            .download_into(remote, &mut file, watch)
            .await
            .map_err(|error| engine_failure(local, error))?;
        if moved == Moved::Cancelled {
            return Ok(moved);
        }
        file.flush()
            .await
            .map_err(|error| local_failure(local, &error))?;
        drop(file);

        // 落としているあいだに、同じ名前が手元にできたかもしれない。**移す直前にもう一度見る。**
        check_destination(local, on_conflict)?;
        tokio::fs::rename(part, local)
            .await
            .map_err(|error| local_failure(local, &error))?;
        Ok(moved)
    }

    /// 転送の控えへ 1 件。**取り消しは「止めた」として残します**（動いたように読ませない）。
    async fn note_watched(
        &self,
        direction: Direction,
        remote: &str,
        moved: &Result<Moved, EngineError>,
    ) {
        let (bytes, outcome) = match moved {
            Ok(Moved::All(bytes)) => (*bytes, Outcome::Done),
            Ok(Moved::Cancelled) => (
                0,
                Outcome::Refused {
                    why: WHY_CANCELLED.to_owned(),
                },
            ),
            Err(error) => (
                0,
                Outcome::Refused {
                    why: error.to_string(),
                },
            ),
        };
        self.note_transfer(Actor::Human, direction, remote, bytes, outcome)
            .await;
    }
}

fn local_failure(local: &Path, error: &std::io::Error) -> EngineError {
    EngineError::Local(format!("{}: {error}", local.display()))
}

fn engine_failure(local: &Path, error: MoveError) -> EngineError {
    match error {
        MoveError::Server(error) => error.into(),
        MoveError::Local(error) => local_failure(local, &error),
    }
}

/// 落とし先と同じフォルダの、まだ無い名前（`.sshboard-<16 桁>.part`）。
///
/// 同じフォルダに置くのは、移すのが名前の付け替えで済むようにするためです
/// （別の場所からだと写しになり、途中で止まると半分のファイルが本来の名前に残る）。
fn part_path(local: &Path) -> PathBuf {
    use std::hash::{BuildHasher, Hasher};

    static SERIAL: AtomicU64 = AtomicU64::new(0);
    // `RandomState` は、OS から取った乱数を種に持つ（依存を足さずに済ませる）。
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(SERIAL.fetch_add(1, Ordering::Relaxed));
    let name = format!(".sshboard-{:016x}.part", hasher.finish());
    local.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_name_sits_beside_the_destination_and_differs_every_time() {
        let local = Path::new("downloads").join("report.pdf");

        let first = part_path(&local);
        let second = part_path(&local);

        assert_eq!(first.parent(), local.parent());
        let name = first.file_name().expect("名前").to_string_lossy();
        assert!(
            name.starts_with(".sshboard-") && name.ends_with(".part"),
            "{name}"
        );
        assert_ne!(first, second, "同じ名前を 2 回出している");
    }
}
