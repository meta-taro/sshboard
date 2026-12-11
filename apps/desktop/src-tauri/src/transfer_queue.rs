//! **人の画面の転送の列。**上げる・落とすを並べ、接続ごとに 1 件ずつ動かします。
//!
//! ここに在るのは列の規則だけです（Tauri も SSH も要りません）。実際に動かすのは
//! 渡された関数で、画面へ知らせるのも渡された関数です。命令は `transfer_cmd.rs`。
//!
//! - **接続ごとに 1 件ずつ。**同じ接続の転送は、並べた順に 1 件ずつ動きます。
//!   別の接続の列は、互いを待ちません
//! - **1 件が失敗しても、残りは続けます。**どれが動いてどれが止まったかは、行ごとに出ます
//! - **進み具合は間引きます**（1 件につき 1 秒に 10 回まで）。区切りごとに画面へ送ると、
//!   速い回線で画面が知らせに埋もれます。終わりの知らせは間引きません
//! - **AI の転送は、ここを通りません。**MCP の口は今までどおりです

use std::collections::BTreeSet;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use sshboard_engine::{CancelFlag, TransferWatch};

use crate::screen_failure::ScreenFailure;

/// 進み具合を画面へ送る間隔の下限（1 件につき 1 秒に 10 回まで）。
pub const PROGRESS_GAP: Duration = Duration::from_millis(100);

/// 終わった行を、いくつまで残すか。**古い方から捨てます**（待ち・動いている行は捨てません）。
pub const MAX_FINISHED_KEPT: usize = 200;

/// 上げるのか落とすのか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    Up,
    Down,
}

/// 1 件の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Waiting,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl Phase {
    fn is_finished(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed | Phase::Cancelled)
    }
}

/// 画面へ渡す 1 件。**手元のパスは載せません**（画面は名前で足ります）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    pub id: u64,
    /// 接続の識別子。
    pub connection: String,
    pub direction: Way,
    pub name: String,
    /// サーバー側のフォルダ。上げ終えたとき、画面がその一覧を読み直すために使います。
    pub remote_dir: String,
    pub state: Phase,
    /// 済んだバイト数。
    pub done: u64,
    /// 全体の大きさ。**分からないあいだは無し**（落とす側は、開いてから分かります）。
    pub total: Option<u64>,
    /// 失敗した理由（符丁）。画面が表示の言語の文にします。
    pub failure: Option<ScreenFailure>,
}

/// 列へ足す 1 件。
#[derive(Debug, Clone)]
pub struct NewItem {
    pub connection: String,
    pub direction: Way,
    pub name: String,
    pub remote_dir: String,
    /// サーバー側のパス。
    pub remote: String,
    /// 手元のパス。
    pub local: PathBuf,
    /// 落とすとき、手元の同じ名前を上書きしてよいか（人がその場で選んだときだけ）。
    pub overwrite: bool,
    pub total: Option<u64>,
}

/// 動かす番になった 1 件。
#[derive(Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub connection: String,
    pub direction: Way,
    pub name: String,
    pub remote: String,
    pub local: PathBuf,
    pub overwrite: bool,
    pub cancel: CancelFlag,
}

/// 1 件の終わり方。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    Done(u64),
    Cancelled,
    Failed(ScreenFailure),
}

struct Held {
    view: ItemView,
    remote: String,
    local: PathBuf,
    overwrite: bool,
    cancel: CancelFlag,
}

impl Held {
    fn job(&self) -> Job {
        Job {
            id: self.view.id,
            connection: self.view.connection.clone(),
            direction: self.view.direction,
            name: self.view.name.clone(),
            remote: self.remote.clone(),
            local: self.local.clone(),
            overwrite: self.overwrite,
            cancel: self.cancel.clone(),
        }
    }
}

/// 列。**並びは足した順。**
#[derive(Default)]
pub struct Queue {
    items: Vec<Held>,
    next_id: u64,
    /// 動かす係が付いている接続。**1 つの接続に係は 1 人**（＝ 1 件ずつ）。
    working: BTreeSet<String>,
}

impl Queue {
    /// 1 件足す。待ちとして並びます。
    pub fn push(&mut self, new: NewItem) -> ItemView {
        self.next_id += 1;
        let view = ItemView {
            id: self.next_id,
            connection: new.connection,
            direction: new.direction,
            name: new.name,
            remote_dir: new.remote_dir,
            state: Phase::Waiting,
            done: 0,
            total: new.total,
            failure: None,
        };
        self.items.push(Held {
            view: view.clone(),
            remote: new.remote,
            local: new.local,
            overwrite: new.overwrite,
            cancel: CancelFlag::new(),
        });
        view
    }

    /// その接続の係になる。**もう係が居れば `false`**（2 人目を立てない）。
    pub fn claim_worker(&mut self, connection: &str) -> bool {
        self.working.insert(connection.to_owned())
    }

    /// その接続の、次に動かす 1 件。**無ければ係を降ります**（同じ鍵の中で降りるので、
    /// 降りた直後に足された 1 件が、係の居ないまま取り残されることはありません）。
    pub fn take_next(&mut self, connection: &str) -> Option<(Job, ItemView)> {
        let next = self
            .items
            .iter_mut()
            .find(|held| held.view.connection == connection && held.view.state == Phase::Waiting);
        let Some(held) = next else {
            self.working.remove(connection);
            return None;
        };
        held.view.state = Phase::Running;
        Some((held.job(), held.view.clone()))
    }

    /// 進み具合を控える。**動いている行だけ。**
    pub fn progress(&mut self, id: u64, done: u64, total: Option<u64>) -> Option<ItemView> {
        let held = self.find(id)?;
        if held.view.state != Phase::Running {
            return None;
        }
        held.view.done = done;
        if total.is_some() {
            held.view.total = total;
        }
        Some(held.view.clone())
    }

    /// 動かし終えた 1 件を、終わった状態にする。
    pub fn settle(&mut self, id: u64, settled: Settled) -> Option<ItemView> {
        let held = self.find(id)?;
        match settled {
            Settled::Done(bytes) => {
                held.view.state = Phase::Done;
                held.view.done = bytes;
                held.view.total = Some(bytes);
            }
            Settled::Cancelled => held.view.state = Phase::Cancelled,
            Settled::Failed(failure) => {
                held.view.state = Phase::Failed;
                held.view.failure = Some(failure);
            }
        }
        let view = held.view.clone();
        self.drop_oldest_finished();
        Some(view)
    }

    /// 1 件取り消す。
    ///
    /// 待ちの行は、その場で取り消しになります（返した行を画面へ知らせる）。
    /// 動いている行は印を立てるだけで、**止まったことは、止まったときに知らせます。**
    pub fn cancel(&mut self, id: u64) -> Option<ItemView> {
        let held = self.find(id)?;
        cancel_one(held)
    }

    /// 待ちと動いている行を、全部取り消す。
    pub fn cancel_all(&mut self) -> Vec<ItemView> {
        self.items.iter_mut().filter_map(cancel_one).collect()
    }

    /// 終わった行を片付ける。**待ちと動いている行は残します。**
    pub fn clear_finished(&mut self) -> Vec<ItemView> {
        self.items.retain(|held| !held.view.state.is_finished());
        self.list()
    }

    pub fn list(&self) -> Vec<ItemView> {
        self.items.iter().map(|held| held.view.clone()).collect()
    }

    fn find(&mut self, id: u64) -> Option<&mut Held> {
        self.items.iter_mut().find(|held| held.view.id == id)
    }

    fn drop_oldest_finished(&mut self) {
        let finished = self
            .items
            .iter()
            .filter(|held| held.view.state.is_finished())
            .count();
        let mut excess = finished.saturating_sub(MAX_FINISHED_KEPT);
        self.items.retain(|held| {
            if excess > 0 && held.view.state.is_finished() {
                excess -= 1;
                return false;
            }
            true
        });
    }
}

fn cancel_one(held: &mut Held) -> Option<ItemView> {
    match held.view.state {
        Phase::Waiting => {
            held.view.state = Phase::Cancelled;
            Some(held.view.clone())
        }
        Phase::Running => {
            held.cancel.cancel();
            None
        }
        Phase::Done | Phase::Failed | Phase::Cancelled => None,
    }
}

/// 進み具合の間引き。**前に通してから [`PROGRESS_GAP`] が経つまで、通しません。**
#[derive(Debug, Default)]
pub struct ProgressGate {
    last: Option<Instant>,
}

impl ProgressGate {
    pub fn passes(&mut self, now: Instant) -> bool {
        let due = self
            .last
            .is_none_or(|last| now.duration_since(last) >= PROGRESS_GAP);
        if due {
            self.last = Some(now);
        }
        due
    }
}

/// 列を、鍵ごと持ち回る形。
pub type SharedQueue = Arc<Mutex<Queue>>;

/// 画面へ 1 件知らせる口。
pub type Tell = Arc<dyn Fn(ItemView) + Send + Sync>;

/// 鍵を取る。**毒が回っていても取ります**（列は、1 件の失敗で止めたくないため）。
pub fn locked(queue: &SharedQueue) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// その接続の列を、**待ちが無くなるまで 1 件ずつ**動かす（係の仕事）。
///
/// 先に [`Queue::claim_worker`] で係になってから呼びます。
pub async fn drain<M, Fut>(queue: SharedQueue, connection: String, mover: M, tell: Tell)
where
    M: Fn(Job, TransferWatch) -> Fut,
    Fut: Future<Output = Settled>,
{
    loop {
        let next = locked(&queue).take_next(&connection);
        let Some((job, started)) = next else {
            return;
        };
        tell(started);

        let id = job.id;
        let watch = watch_for(&queue, &job, &tell);
        let settled = mover(job, watch).await;

        let finished = locked(&queue).settle(id, settled);
        if let Some(view) = finished {
            tell(view);
        }
    }
}

/// 1 件の見張り。進み具合を列へ控え、間引いて画面へ知らせます。
fn watch_for(queue: &SharedQueue, job: &Job, tell: &Tell) -> TransferWatch {
    let queue = Arc::clone(queue);
    let tell = Arc::clone(tell);
    let gate = Mutex::new(ProgressGate::default());
    let id = job.id;
    TransferWatch::new(job.cancel.clone(), move |done, total| {
        let Some(view) = locked(&queue).progress(id, done, total) else {
            return;
        };
        let due = gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .passes(Instant::now());
        if due {
            tell(view);
        }
    })
}

#[cfg(test)]
#[path = "transfer_queue_tests.rs"]
mod tests;
