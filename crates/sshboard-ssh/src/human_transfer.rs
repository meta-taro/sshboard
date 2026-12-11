//! 人の画面の転送。**進み具合を知らせ、途中で取り消せます。**
//!
//! AI の書き込み（`fenced_write.rs`）とは別の道です。**ここを通るのは画面の人だけ**で、
//! 書き込みの囲いは掛かりません（人は普通の SFTP クライアントとして使える）。
//! 帯には、丸ごと送っていた頃と同じ 1 行が、同じく人の行として出ます。
//!
//! ## 取り消した上げ方が、宛先の名前に途中までのファイルを残さないために
//!
//! 同じディレクトリの仮の名前へ書き、書き終えてから本来の名前へ移します
//! （AI の書き込みと同じ部品）。取り消し・失敗のときは、仮のファイルを消します。
//! 宛先に在ったファイルは、書き終えるまで元のままです。
//!
//! **仮の名前を使えない宛先は、その場で書きます** —— リンク（辿った先へ書く。リンクを
//! 普通のファイルに置き換えない）・装置や FIFO・ディレクトリに書けないが在るファイルには
//! 書ける所。そして**入れ替えると持ち主やグループが変わってしまうファイル**
//! （ほかの利用者が持ち主のもの・グループを合わせられないもの）。その場で書くと、開いた時点で元の中身が空になるので、**途中でやめると
//! 壊れたファイルが残ります。**そのため、この道だけは書き始めたら取り消しを聞かず、
//! 最後まで書きます。
//!
//! ## 中身をメモリへ載せない
//!
//! 区切って読み、区切って書きます。大きさの上限はありません。

use std::sync::Arc;

use russh_sftp::client::fs::File;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use sshboard_band::Actor;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

use crate::fenced_write::{is_denied, place, sibling_name, MODE_BITS};
use crate::session::{sftp_failure, write_failure, SshError, SshSession};

/// 1 回に読んで書く大きさ。進み具合はこの区切りごとに知らせます。
const CHUNK: usize = 256 * 1024;

/// 取り消しの印。**写しのどれからでも立てられ、どれからでも見えます。**
#[derive(Clone, Debug)]
pub struct CancelFlag(Arc<watch::Sender<bool>>);

impl CancelFlag {
    pub fn new() -> Self {
        Self(Arc::new(watch::channel(false).0))
    }

    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    /// 取り消されるまで待つ。
    pub async fn cancelled(&self) {
        let mut seeing = self.0.subscribe();
        // 送り手は自分が持っているので、閉じて終わることはありません。
        let _ = seeing.wait_for(|cancelled| *cancelled).await;
    }
}

impl Default for CancelFlag {
    fn default() -> Self {
        Self::new()
    }
}

type OnProgress = dyn Fn(u64, Option<u64>) + Send + Sync;

/// 転送 1 件の見張り：取り消しの印と、進み具合の届け先。
pub struct TransferWatch {
    cancel: CancelFlag,
    on_progress: Box<OnProgress>,
}

impl TransferWatch {
    /// `on_progress` には、済んだバイト数と全体の大きさ（分かるとき）が届きます。
    pub fn new(
        cancel: CancelFlag,
        on_progress: impl Fn(u64, Option<u64>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            cancel,
            on_progress: Box::new(on_progress),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// 進み具合を届ける。
    pub fn report(&self, done: u64, total: Option<u64>) {
        (self.on_progress)(done, total);
    }
}

/// 転送の終わり方。**取り消しは失敗ではありません。**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// 最後まで動いた（バイト数）。
    All(u64),
    /// 人が取り消した。宛先の名前には何も残していません。
    Cancelled,
}

/// 転送の失敗。**どちら側で起きたか**を分けます（人が直す所が違うため）。
#[derive(Debug)]
pub enum MoveError {
    /// サーバーの側。
    Server(SshError),
    /// 手元の側（読めない・書けない）。
    Local(std::io::Error),
}

impl From<SshError> for MoveError {
    fn from(error: SshError) -> Self {
        Self::Server(error)
    }
}

/// 読む側と書く側の、どちらで止まったか。
enum PumpError {
    Read(std::io::Error),
    Write(std::io::Error),
}

/// 宛先の名前に在るもの（**辿らずに**見たもの）から決めた、書き方。
enum Plan {
    /// 仮の名前へ書いてから移す。`existing` は、宛先に在る普通のファイル（無ければ `None`）。
    Staged { existing: Option<Identity> },
    /// その場で書く（リンク・装置など）。
    InPlace,
}

/// ファイルの持ち主・グループ・権限。サーバーが返さなかった欄は `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Identity {
    uid: Option<u32>,
    gid: Option<u32>,
    mode: Option<u32>,
}

impl Identity {
    fn of(meta: &FileAttributes) -> Self {
        Self {
            uid: meta.uid,
            gid: meta.gid,
            mode: meta.permissions,
        }
    }
}

/// 在るファイルを、仮のファイルで入れ替えてよいか。
#[derive(Debug, PartialEq, Eq)]
enum Replace {
    /// 持ち主もグループも同じ。そのまま入れ替えてよい。
    AsIs,
    /// 持ち主は同じだが、グループが違う。**仮のファイルのグループを合わせてから**入れ替える。
    WithGroup { uid: u32, gid: u32 },
    /// 入れ替えると持ち主が変わる（か、分からない）。**その場で書く。**
    InPlace,
}

/// 在るファイルと、いま作った仮のファイルを比べて決める。
///
/// 入れ替えは「新しいファイルを作って名前を付け替える」ことなので、持ち主は
/// 繋いでいる利用者に、グループはその利用者（かディレクトリ）の既定に変わります。
/// サービスの利用者が持ち主で、グループで書ける設定ファイルを人が上書きすると、
/// サービスの側から読めなく・書けなくなることがあります。**黙って変えません。**
///
/// 繋いでいる利用者が誰かは、SFTP では聞けません。**いま作った仮のファイルの持ち主**が
/// それです。分からない欄が在れば、変えない側（その場で書く）へ倒します。
fn replacement_for(existing: Identity, staged: Identity) -> Replace {
    let (Some(owner), Some(me)) = (existing.uid, staged.uid) else {
        return Replace::InPlace;
    };
    if owner != me {
        return Replace::InPlace;
    }
    match (existing.gid, staged.gid) {
        (Some(wanted), Some(given)) if wanted == given => Replace::AsIs,
        (Some(wanted), _) => Replace::WithGroup {
            uid: me,
            gid: wanted,
        },
        (None, _) => Replace::InPlace,
    }
}

/// 上げる 1 件：どこへ・どこから・どれだけ・誰が見張るか。
struct Upload<'a, R> {
    path: &'a str,
    source: &'a mut R,
    total: u64,
    watch: &'a TransferWatch,
}

impl SshSession {
    /// 手元から読みながら、ファイルを 1 つ上げる。**書く前に帯へ出します。**
    ///
    /// `total` は帯の 1 行と進み具合に使う、手元のファイルの大きさです。
    pub async fn upload_from<R>(
        &self,
        path: &str,
        source: &mut R,
        total: u64,
        watch: &TransferWatch,
    ) -> Result<Moved, MoveError>
    where
        R: AsyncRead + Unpin + Send,
    {
        // 待っているあいだに取り消されたものは、帯にも出さず、サーバーにも触らない。
        if watch.is_cancelled() {
            return Ok(Moved::Cancelled);
        }
        self.show(Actor::Human, &format!("upload {path} ({total} bytes)"))
            .await?;

        let sftp = self.sftp().await?;
        let upload = Upload {
            path,
            source,
            total,
            watch,
        };
        let moved = match plan_for(&sftp, path).await? {
            Plan::Staged { existing } => upload_staged(&sftp, upload, existing).await,
            Plan::InPlace => upload_in_place(&sftp, upload).await,
        }?;
        if moved == Moved::Cancelled {
            self.show_cancelled("upload", path).await;
        }
        Ok(moved)
    }

    /// サーバーのファイルを 1 つ、渡された書き先へ流す。**読む前に帯へ出します。**
    ///
    /// 書き先（手元の仮のファイル）の後始末は、呼ぶ側の仕事です。
    pub async fn download_into<W>(
        &self,
        path: &str,
        sink: &mut W,
        watch: &TransferWatch,
    ) -> Result<Moved, MoveError>
    where
        W: AsyncWrite + Unpin + Send,
    {
        if watch.is_cancelled() {
            return Ok(Moved::Cancelled);
        }
        self.show(Actor::Human, &format!("read {path}")).await?;

        let sftp = self.sftp().await?;
        let mut file = sftp
            .open(path)
            .await
            .map_err(|error| sftp_failure(path, error))?;
        // 大きさが取れなくても落とせます（進み具合に全体が出ないだけ）。
        let total = file.metadata().await.ok().and_then(|meta| meta.size);

        let moved = match pump(&mut file, sink, total, watch, true).await {
            Ok(moved) => moved,
            Err(PumpError::Read(error)) => return Err(server_side(path, &error)),
            Err(PumpError::Write(error)) => return Err(MoveError::Local(error)),
        };
        if moved == Moved::Cancelled {
            self.show_cancelled("read", path).await;
        }
        Ok(moved)
    }

    /// 取り消したことを帯へ残す。**先の 1 行だけだと、動いたように読めます。**
    ///
    /// 帯へ出せなくても、取り消しはもう済んでいるので、結果は変えません。
    async fn show_cancelled(&self, what: &str, path: &str) {
        let _ = self
            .show(Actor::Human, &format!("cancelled {what} {path}"))
            .await;
    }
}

fn server_side(path: &str, error: &std::io::Error) -> MoveError {
    MoveError::Server(SshError::Command(format!("{path}: {error}")))
}

/// 宛先の名前を**辿らずに**見て、書き方を決める。
async fn plan_for(sftp: &SftpSession, path: &str) -> Result<Plan, SshError> {
    match sftp.symlink_metadata(path).await {
        // **リンクを先に見る。**種別のビットが重なるので、あとで見ると普通のファイルに読めます。
        Ok(meta) if meta.is_symlink() => Ok(Plan::InPlace),
        Ok(meta) if meta.is_dir() => Err(SshError::IsDirectory(path.to_owned())),
        Ok(meta) if meta.is_regular() => Ok(Plan::Staged {
            existing: Some(Identity::of(&meta)),
        }),
        Ok(_) => Ok(Plan::InPlace),
        Err(error) => match sftp_failure(path, error) {
            SshError::NoSuchPath(_) => Ok(Plan::Staged { existing: None }),
            // 見られない理由は、書いてみたときの断りのほうが詳しい。
            _ => Ok(Plan::InPlace),
        },
    }
}

async fn upload_staged<R>(
    sftp: &SftpSession,
    upload: Upload<'_, R>,
    existing: Option<Identity>,
) -> Result<Moved, MoveError>
where
    R: AsyncRead + Unpin + Send,
{
    let path = upload.path;
    let temp = sibling_name(path, "tmp");
    let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
    let file = match sftp.open_with_flags(temp.as_str(), flags).await {
        Ok(file) => file,
        // ディレクトリには作れないが、在るファイルには書ける（設定ファイルによくある形）。
        Err(error) if is_denied(&error) && existing.is_some() => {
            return upload_in_place(sftp, upload).await;
        }
        Err(error) => return Err(write_failure(sftp, path, error).await.into()),
    };

    // 在るファイルを入れ替えるなら、**持ち主とグループが変わらないときだけ。**
    if let Some(existing) = existing {
        if !dressed_like(&file, existing).await {
            drop(file);
            let _ = sftp.remove_file(temp.as_str()).await;
            return upload_in_place(sftp, upload).await;
        }
    }

    let filled = fill_and_place(sftp, file, &temp, upload).await;
    if !matches!(filled, Ok(Moved::All(_))) {
        // 取り消し・失敗。**仮のファイルを残さない。**消せなくても、返すのは元の結果です。
        let _ = sftp.remove_file(temp.as_str()).await;
    }
    filled
}

/// 仮のファイルを、在るファイルと同じ持ち主・グループ・権限にする。
///
/// **できなかったら `false`**（呼ぶ側は、その場で書く道へ回ります）。
/// サーバーが「変えた」と答えても信じず、変えたあとの属性を読み直して確かめます。
async fn dressed_like(file: &File, existing: Identity) -> bool {
    let Ok(staged) = file.metadata().await else {
        return false;
    };
    let regroup = match replacement_for(existing, Identity::of(&staged)) {
        Replace::InPlace => return false,
        Replace::AsIs => None,
        Replace::WithGroup { uid, gid } => Some((uid, gid)),
    };
    if let Some((uid, gid)) = regroup {
        // 持ち主とグループは 1 組で送る決まりなので、持ち主（変えない）も添えます。
        let mut attrs = FileAttributes::empty();
        attrs.uid = Some(uid);
        attrs.gid = Some(gid);
        if file.set_metadata(attrs).await.is_err() {
            return false;
        }
    }
    // グループを変えると落ちる権限のビットが在るので、権限はそのあとに付けます。
    if let Some(mode) = existing.mode {
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(mode & MODE_BITS);
        if file.set_metadata(attrs).await.is_err() {
            return false;
        }
    }
    let Ok(now) = file.metadata().await else {
        return false;
    };
    let same_mode = match (existing.mode, now.permissions) {
        (Some(wanted), Some(given)) => wanted & MODE_BITS == given & MODE_BITS,
        (None, _) => true,
        (Some(_), None) => false,
    };
    now.uid == existing.uid && now.gid == existing.gid && same_mode
}

async fn fill_and_place<R>(
    sftp: &SftpSession,
    mut file: File,
    temp: &str,
    upload: Upload<'_, R>,
) -> Result<Moved, MoveError>
where
    R: AsyncRead + Unpin + Send,
{
    let Upload {
        path,
        source,
        total,
        watch,
    } = upload;
    let moved = match pump(source, &mut file, Some(total), watch, true).await {
        Ok(Moved::Cancelled) => return Ok(Moved::Cancelled),
        Ok(moved) => moved,
        Err(PumpError::Read(error)) => return Err(MoveError::Local(error)),
        Err(PumpError::Write(error)) => return Err(server_side(path, &error)),
    };
    file.shutdown()
        .await
        .map_err(|error| server_side(path, &error))?;
    place(sftp, temp, path).await?;
    Ok(moved)
}

/// その場で書く。**書き始めたら取り消しを聞きません**（途中でやめると壊れたファイルが残る）。
async fn upload_in_place<R>(sftp: &SftpSession, upload: Upload<'_, R>) -> Result<Moved, MoveError>
where
    R: AsyncRead + Unpin + Send,
{
    let Upload {
        path,
        source,
        total,
        watch,
    } = upload;
    if watch.is_cancelled() {
        return Ok(Moved::Cancelled);
    }
    let mut file = match sftp.create(path).await {
        Ok(file) => file,
        Err(error) => return Err(write_failure(sftp, path, error).await.into()),
    };
    let moved = match pump(source, &mut file, Some(total), watch, false).await {
        Ok(moved) => moved,
        Err(PumpError::Read(error)) => return Err(MoveError::Local(error)),
        Err(PumpError::Write(error)) => return Err(server_side(path, &error)),
    };
    file.shutdown()
        .await
        .map_err(|error| server_side(path, &error))?;
    Ok(moved)
}

/// 区切って読み、区切って書く。区切りごとに進み具合を知らせます。
///
/// `cancellable` のときは、区切りの前と、読み書きを待っているあいだに取り消しを見ます
/// （相手が黙ったままでも、取り消しは効く）。
async fn pump<R, W>(
    source: &mut R,
    sink: &mut W,
    total: Option<u64>,
    watch: &TransferWatch,
    cancellable: bool,
) -> Result<Moved, PumpError>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let mut buffer = vec![0u8; CHUNK];
    let mut done: u64 = 0;
    loop {
        let read = tokio::select! {
            biased;
            () = watch.cancel.cancelled(), if cancellable => return Ok(Moved::Cancelled),
            read = source.read(&mut buffer) => read.map_err(PumpError::Read)?,
        };
        if read == 0 {
            return Ok(Moved::All(done));
        }
        tokio::select! {
            biased;
            () = watch.cancel.cancelled(), if cancellable => return Ok(Moved::Cancelled),
            written = sink.write_all(&buffer[..read]) => written.map_err(PumpError::Write)?,
        }
        done += read as u64;
        watch.report(done, total);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn who(uid: Option<u32>, gid: Option<u32>) -> Identity {
        Identity {
            uid,
            gid,
            mode: Some(0o664),
        }
    }

    #[test]
    fn my_own_file_in_my_own_group_is_swapped_as_it_is() {
        let verdict = replacement_for(who(Some(1000), Some(1000)), who(Some(1000), Some(1000)));

        assert_eq!(verdict, Replace::AsIs);
    }

    #[test]
    fn a_file_owned_by_someone_else_is_never_swapped() {
        // 入れ替えると、持ち主が繋いでいる利用者に変わる。
        let verdict = replacement_for(who(Some(48), Some(1002)), who(Some(1000), Some(1000)));

        assert_eq!(verdict, Replace::InPlace);
        // グループが同じでも、持ち主が違えば同じこと。
        let same_group = replacement_for(who(Some(48), Some(1000)), who(Some(1000), Some(1000)));
        assert_eq!(same_group, Replace::InPlace);
    }

    #[test]
    fn my_own_file_in_another_group_is_swapped_only_after_matching_the_group() {
        let verdict = replacement_for(who(Some(1000), Some(1002)), who(Some(1000), Some(1000)));

        assert_eq!(
            verdict,
            Replace::WithGroup {
                uid: 1000,
                gid: 1002
            }
        );
    }

    #[test]
    fn an_owner_the_server_did_not_tell_is_treated_as_someone_else() {
        // 分からないときは、変えない側へ倒す。
        for (existing, staged) in [
            (who(None, Some(1000)), who(Some(1000), Some(1000))),
            (who(Some(1000), Some(1000)), who(None, Some(1000))),
            (who(Some(1000), None), who(Some(1000), Some(1000))),
        ] {
            assert_eq!(replacement_for(existing, staged), Replace::InPlace);
        }
    }

    fn watch_recording() -> (TransferWatch, CancelFlag, Arc<Mutex<Vec<u64>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let cancel = CancelFlag::new();
        let sink = Arc::clone(&seen);
        let watch = TransferWatch::new(cancel.clone(), move |done, _| {
            sink.lock().expect("毒").push(done);
        });
        (watch, cancel, seen)
    }

    async fn pumped<R>(source: &mut R, watch: &TransferWatch, cancellable: bool) -> (Moved, Vec<u8>)
    where
        R: AsyncRead + Unpin + Send,
    {
        let mut sink: Vec<u8> = Vec::new();
        let moved = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            pump(source, &mut sink, None, watch, cancellable),
        )
        .await
        .expect("終わらない");
        match moved {
            Ok(moved) => (moved, sink),
            Err(_) => panic!("流せない"),
        }
    }

    #[tokio::test]
    async fn everything_read_is_written_and_progress_ends_at_the_size() {
        let bytes: Vec<u8> = (0..CHUNK * 2 + 17).map(|n| (n % 251) as u8).collect();
        let (watch, _cancel, seen) = watch_recording();

        let (moved, sink) = pumped(&mut bytes.as_slice(), &watch, true).await;

        assert_eq!(moved, Moved::All(bytes.len() as u64));
        assert!(sink == bytes);
        let seen = seen.lock().expect("毒").clone();
        assert_eq!(seen.len(), 3, "区切りごとに 1 回: {seen:?}");
        assert_eq!(seen.last(), Some(&(bytes.len() as u64)));
    }

    #[tokio::test]
    async fn a_cancel_between_chunks_stops_before_the_next_one() {
        let bytes = vec![7u8; CHUNK * 4];
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        let watch = TransferWatch::new(cancel, move |_, _| flag.cancel());

        let (moved, sink) = pumped(&mut bytes.as_slice(), &watch, true).await;

        assert_eq!(moved, Moved::Cancelled);
        assert_eq!(sink.len(), CHUNK, "取り消したあとに次の区切りを書いている");
    }

    #[tokio::test]
    async fn a_cancel_is_heard_while_the_other_side_is_silent() {
        // 相手が黙ったままでも、取り消しは効くこと。
        let (mut never_answers, _kept_open) = tokio::io::duplex(8);
        let (watch, cancel, _seen) = watch_recording();
        let cancelling = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            cancel.cancel();
        });

        let (moved, _sink) = pumped(&mut never_answers, &watch, true).await;

        assert_eq!(moved, Moved::Cancelled);
        cancelling.await.expect("パニック");
    }

    #[tokio::test]
    async fn writing_in_place_does_not_listen_to_a_cancel() {
        // その場で書く道は、途中でやめると壊れたファイルが残るので、最後まで書く。
        let bytes = vec![7u8; CHUNK * 3];
        let cancel = CancelFlag::new();
        let flag = cancel.clone();
        let watch = TransferWatch::new(cancel, move |_, _| flag.cancel());

        let (moved, sink) = pumped(&mut bytes.as_slice(), &watch, false).await;

        assert_eq!(moved, Moved::All(bytes.len() as u64));
        assert_eq!(sink.len(), bytes.len());
    }
}
