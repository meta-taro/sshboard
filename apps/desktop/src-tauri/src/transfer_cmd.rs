//! 人の画面から転送を頼む口。**頼まれたものは列に並び、接続ごとに 1 件ずつ動きます。**
//!
//! 列の規則は `transfer_queue.rs`、実際に動かすのは実行体（`sshboard-engine`）です。
//! MCP と同じ実行体・同じ 1 本の SSH を通ります（裏で別のセッションを張りません）。
//!
//! ここは**人の操作**なので、書き込みの囲いは掛かりません。AI の転送はここを通らず、
//! MCP の口のまま変わりません。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sshboard_engine::{Engine, Moved, OnConflict, TransferWatch};
use tauri::{AppHandle, Emitter, State};

use crate::screen_failure::ScreenFailure;
use crate::session_cmd::{join_remote, safe_local_name};
use crate::transfer_queue::{
    drain, locked, ItemView, Job, NewItem, Settled, SharedQueue, Tell, Way,
};

/// 列の 1 件が変わったことを画面へ知らせるイベント（並んだ・動き出した・進んだ・終わった）。
pub const QUEUE_EVENT: &str = "transfer-queue://item";

/// アプリが持つ列と、それを動かす実行体。
pub struct TransferQueue {
    queue: SharedQueue,
    engine: Arc<Engine>,
}

impl TransferQueue {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            queue: SharedQueue::default(),
            engine,
        }
    }
}

/// 手元のファイルを、上げる列に並べる。**並べたら、すぐ返ります**（動くのは列の番が来てから）。
#[tauri::command]
pub async fn remote_upload(
    connection: String,
    local_paths: Vec<String>,
    remote_dir: String,
    app: AppHandle,
    queue: State<'_, TransferQueue>,
) -> Result<Vec<ItemView>, ScreenFailure> {
    let items = uploads(&connection, &local_paths, &remote_dir)?;
    Ok(enqueue(&app, &queue, &connection, items))
}

/// 落とす頼み。画面が 1 回に送る分です。
struct DownloadAsk {
    connection: String,
    names: Vec<String>,
    remote_dir: String,
    local_dir: String,
    /// 真になるのは、**人が画面で「上書きする」を選んだとき**だけです。
    overwrite: bool,
}

/// サーバーのファイルを、落とす列に並べる。**並べたら、すぐ返ります。**
///
/// 既定では、同じ名前が手元にあれば、並べる前に断ります。
#[tauri::command]
pub async fn remote_download(
    connection: String,
    names: Vec<String>,
    remote_dir: String,
    local_dir: String,
    overwrite: bool,
    app: AppHandle,
    queue: State<'_, TransferQueue>,
) -> Result<Vec<ItemView>, ScreenFailure> {
    let ask = DownloadAsk {
        connection,
        names,
        remote_dir,
        local_dir,
        overwrite,
    };
    let items = downloads(&ask)?;
    Ok(enqueue(&app, &queue, &ask.connection, items))
}

/// いまの列。**画面を開き直したときの取りこぼし対策。**
#[tauri::command]
pub fn transfer_queue_list(queue: State<'_, TransferQueue>) -> Vec<ItemView> {
    locked(&queue.queue).list()
}

/// 1 件取り消す。動いている行は、止まったときに知らせが届きます。
#[tauri::command]
pub fn transfer_cancel(id: u64, app: AppHandle, queue: State<'_, TransferQueue>) {
    let cancelled = locked(&queue.queue).cancel(id);
    if let Some(view) = cancelled {
        emit(&app, view);
    }
}

/// 待ちと動いている行を、全部取り消す。
#[tauri::command]
pub fn transfer_cancel_all(app: AppHandle, queue: State<'_, TransferQueue>) {
    let cancelled = locked(&queue.queue).cancel_all();
    for view in cancelled {
        emit(&app, view);
    }
}

/// 終わった行を片付けて、残った列を返す。
#[tauri::command]
pub fn transfer_clear_finished(queue: State<'_, TransferQueue>) -> Vec<ItemView> {
    locked(&queue.queue).clear_finished()
}

fn emit(app: &AppHandle, view: ItemView) {
    if let Err(error) = app.emit(QUEUE_EVENT, view) {
        eprintln!("[sshboard] 転送の列の変化を画面へ渡せません: {error}");
    }
}

/// 列へ足し、その接続に係が居なければ立てる。
fn enqueue(
    app: &AppHandle,
    transfers: &TransferQueue,
    connection: &str,
    items: Vec<NewItem>,
) -> Vec<ItemView> {
    let TransferQueue { queue, engine } = transfers;
    let (queued, needs_worker) = {
        let mut held = locked(queue);
        let queued: Vec<ItemView> = items.into_iter().map(|item| held.push(item)).collect();
        let needs_worker = !queued.is_empty() && held.claim_worker(connection);
        (queued, needs_worker)
    };
    // 並んだことも知らせる（待ちの行が、動き出す前から画面に出るように）。
    for view in &queued {
        emit(app, view.clone());
    }
    if needs_worker {
        let engine = Arc::clone(engine);
        let app = app.clone();
        let tell: Tell = Arc::new(move |view| emit(&app, view));
        let mover = move |job: Job, watch: TransferWatch| {
            let engine = Arc::clone(&engine);
            async move { move_one(&engine, &job, &watch).await }
        };
        tauri::async_runtime::spawn(drain(Arc::clone(queue), connection.to_owned(), mover, tell));
    }
    queued
}

/// 1 件を実際に動かす。**帯に出すのも、控えに残すのも、実行体の仕事です。**
async fn move_one(engine: &Engine, job: &Job, watch: &TransferWatch) -> Settled {
    let moved = match job.direction {
        Way::Up => engine
            .on(
                &job.connection,
                engine.upload_file_watched(&job.local, &job.remote, watch),
            )
            .await
            .map_err(|error| ScreenFailure::from(error).reading_local(job.local.to_string_lossy())),
        Way::Down => {
            // 並べたあとに、同じ名前が手元にできたかもしれない。**動かす直前にもう一度見る。**
            if !job.overwrite && job.local.exists() {
                return Settled::Failed(ScreenFailure::local_exists(&job.name));
            }
            let on_conflict = if job.overwrite {
                OnConflict::Overwrite
            } else {
                OnConflict::Refuse
            };
            engine
                .on(
                    &job.connection,
                    engine.download_file_watched(&job.remote, &job.local, on_conflict, watch),
                )
                .await
                .map_err(|error| {
                    ScreenFailure::from(error).writing_local(job.local.to_string_lossy())
                })
        }
    };
    match moved {
        Ok(Moved::All(bytes)) => Settled::Done(bytes),
        Ok(Moved::Cancelled) => Settled::Cancelled,
        Err(failure) => Settled::Failed(failure),
    }
}

/// 上げる分を、列へ足す形にする。**名前を取り出せないものが 1 つでも在れば、何も並べません。**
fn uploads(
    connection: &str,
    local_paths: &[String],
    remote_dir: &str,
) -> Result<Vec<NewItem>, ScreenFailure> {
    local_paths
        .iter()
        .map(|local| {
            let path = PathBuf::from(local);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .ok_or_else(|| ScreenFailure::no_file_name(local))?;
            Ok(NewItem {
                connection: connection.to_owned(),
                direction: Way::Up,
                remote: join_remote(remote_dir, &name),
                remote_dir: remote_dir.to_owned(),
                // 大きさが読めなくても並べます（読めない理由は、動かす番で出ます）。
                total: std::fs::metadata(&path).ok().map(|meta| meta.len()),
                name,
                local: path,
                overwrite: false,
            })
        })
        .collect()
}

/// 落とす分を、列へ足す形にする。**断る理由が 1 つでも在れば、何も並べません**
/// （半分だけ並ぶと、どれが落ちてどれが落ちないのかが分からなくなる）。
fn downloads(ask: &DownloadAsk) -> Result<Vec<NewItem>, ScreenFailure> {
    let local_dir = Path::new(&ask.local_dir);
    if !local_dir.is_dir() {
        return Err(ScreenFailure::local_dir_missing(&ask.local_dir));
    }
    ask.names
        .iter()
        .map(|requested| {
            let name = safe_local_name(requested)?;
            let local = local_dir.join(name);
            // **名前の検査だけに頼らない。**Windows の `C:x`（ドライブ相対）のように、
            // 区切り文字が無いのに階層が変わる書き方がある。
            // 実際に繋いだ結果が、人が選んだディレクトリの直下かどうかで見る。
            if local.parent() != Some(local_dir) {
                return Err(ScreenFailure::unsafe_name(name));
            }
            // **同じ名前が手元に在れば、サーバーへ行く前に断る。**
            if !ask.overwrite && local.exists() {
                return Err(ScreenFailure::local_exists(name));
            }
            Ok(NewItem {
                connection: ask.connection.clone(),
                direction: Way::Down,
                name: name.to_owned(),
                remote_dir: ask.remote_dir.clone(),
                remote: join_remote(&ask.remote_dir, name),
                local,
                overwrite: ask.overwrite,
                total: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(names: &[&str], local_dir: &Path, overwrite: bool) -> DownloadAsk {
        DownloadAsk {
            connection: "a".to_owned(),
            names: names.iter().map(|name| (*name).to_owned()).collect(),
            remote_dir: "/srv".to_owned(),
            local_dir: local_dir.to_string_lossy().into_owned(),
            overwrite,
        }
    }

    /// 試験ごとの、空の置き場。
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sshboard-transfer-cmd-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("置き場を作れない");
        dir
    }

    #[test]
    fn an_upload_is_queued_under_its_file_name_with_its_size() {
        let dir = scratch("upload");
        let local = dir.join("notes.txt");
        std::fs::write(&local, b"1234567").expect("書けない");

        let items = uploads("a", &[local.to_string_lossy().into_owned()], "/srv/app/")
            .expect("並べられない");

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "notes.txt");
        assert_eq!(items[0].remote, "/srv/app/notes.txt");
        assert_eq!(items[0].total, Some(7));
        assert_eq!(items[0].direction, Way::Up);
    }

    #[test]
    fn a_path_without_a_file_name_queues_nothing() {
        let refused = uploads("a", &["/".to_owned()], "/srv/app").expect_err("並べている");

        assert_eq!(refused.code, "noFileName");
    }

    #[test]
    fn a_download_into_a_missing_folder_queues_nothing() {
        let dir = scratch("missing");

        let refused =
            downloads(&ask(&["a.log"], &dir.join("gone"), false)).expect_err("並べている");

        assert_eq!(refused.code, "localDirMissing");
    }

    #[test]
    fn one_existing_local_name_refuses_the_whole_batch_and_names_it() {
        // 半分だけ並ぶと、どれが落ちてどれが落ちないのかが分からなくなる。
        let dir = scratch("exists");
        std::fs::write(dir.join("b.log"), b"kept").expect("書けない");

        let refused = downloads(&ask(&["a.log", "b.log"], &dir, false)).expect_err("並べている");

        assert_eq!(refused.code, "localExists");
        assert_eq!(refused.item.as_deref(), Some("b.log"));
    }

    #[test]
    fn overwriting_is_queued_only_when_the_person_chose_it() {
        let dir = scratch("overwrite");
        std::fs::write(dir.join("b.log"), b"kept").expect("書けない");

        let items = downloads(&ask(&["b.log"], &dir, true)).expect("並べられない");

        assert!(items[0].overwrite);
        assert_eq!(items[0].remote, "/srv/b.log");
        assert_eq!(items[0].local, dir.join("b.log"));
    }

    #[test]
    fn a_name_that_climbs_out_of_the_folder_queues_nothing() {
        let dir = scratch("climb");

        let refused = downloads(&ask(&["../x"], &dir, false)).expect_err("並べている");

        assert_eq!(refused.code, "unsafeName");
    }
}
