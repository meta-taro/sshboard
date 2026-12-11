//! 転送の列の規則。**サーバーも画面も要りません。**

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

fn item(connection: &str, name: &str) -> NewItem {
    NewItem {
        connection: connection.to_owned(),
        direction: Way::Up,
        name: name.to_owned(),
        remote_dir: "/srv/app".to_owned(),
        remote: format!("/srv/app/{name}"),
        local: PathBuf::from(name),
        overwrite: false,
        total: Some(10),
    }
}

fn shared() -> SharedQueue {
    Arc::new(Mutex::new(Queue::default()))
}

/// 画面へ届いた知らせを控える口。
fn told() -> (Tell, Arc<Mutex<Vec<ItemView>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let tell: Tell = Arc::new(move |view| sink.lock().expect("毒").push(view));
    (tell, seen)
}

fn states(queue: &SharedQueue) -> Vec<(String, Phase)> {
    locked(queue)
        .list()
        .into_iter()
        .map(|view| (view.name, view.state))
        .collect()
}

#[test]
fn a_new_item_waits_and_numbers_never_repeat() {
    let mut queue = Queue::default();

    let first = queue.push(item("a", "one.txt"));
    let second = queue.push(item("a", "two.txt"));

    assert_eq!(first.state, Phase::Waiting);
    assert_eq!(first.done, 0);
    assert_ne!(first.id, second.id);
}

#[test]
fn one_connection_gets_one_worker() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));

    assert!(queue.claim_worker("a"));
    assert!(!queue.claim_worker("a"), "同じ接続に係を 2 人立てている");
    assert!(queue.claim_worker("b"), "別の接続は、互いを待たない");
}

#[test]
fn the_worker_steps_down_when_nothing_waits_and_can_be_claimed_again() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    assert!(queue.claim_worker("a"));
    let (job, _) = queue.take_next("a").expect("待ちが在るのに取れない");
    queue.settle(job.id, Settled::Done(10));

    assert!(queue.take_next("a").is_none());

    assert!(queue.claim_worker("a"), "係が降りていない");
}

#[test]
fn items_are_taken_in_the_order_they_were_added_and_only_for_that_connection() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    queue.push(item("b", "other.txt"));
    queue.push(item("a", "two.txt"));

    let (first, view) = queue.take_next("a").expect("取れない");
    let (second, _) = queue.take_next("a").expect("取れない");

    assert_eq!(view.state, Phase::Running);
    assert_eq!(first.name, "one.txt");
    assert_eq!(second.name, "two.txt");
    assert!(queue.take_next("a").is_none());
}

#[test]
fn cancelling_a_waiting_item_settles_it_at_once_and_it_is_never_run() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    let waiting = queue.push(item("a", "two.txt"));

    let cancelled = queue.cancel(waiting.id).expect("知らせる行が無い");

    assert_eq!(cancelled.state, Phase::Cancelled);
    let (job, _) = queue.take_next("a").expect("取れない");
    assert_eq!(job.name, "one.txt");
    assert!(queue.take_next("a").is_none(), "取り消した行を動かしている");
}

#[test]
fn cancelling_a_running_item_only_raises_its_flag() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    let (job, _) = queue.take_next("a").expect("取れない");

    let told_now = queue.cancel(job.id);

    assert!(told_now.is_none(), "止まる前に、止まったと知らせている");
    assert!(job.cancel.is_cancelled());
    assert_eq!(queue.list()[0].state, Phase::Running);
}

#[test]
fn cancelling_a_finished_item_changes_nothing() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    let (job, _) = queue.take_next("a").expect("取れない");
    queue.settle(job.id, Settled::Done(10));

    assert!(queue.cancel(job.id).is_none());

    assert_eq!(queue.list()[0].state, Phase::Done);
}

#[test]
fn cancel_all_stops_what_waits_and_flags_what_runs() {
    let mut queue = Queue::default();
    queue.push(item("a", "running.txt"));
    queue.push(item("a", "waiting.txt"));
    queue.push(item("b", "elsewhere.txt"));
    let (job, _) = queue.take_next("a").expect("取れない");

    let cancelled = queue.cancel_all();

    let names: Vec<&str> = cancelled.iter().map(|view| view.name.as_str()).collect();
    assert_eq!(names, ["waiting.txt", "elsewhere.txt"]);
    assert!(job.cancel.is_cancelled());
}

#[test]
fn progress_is_kept_only_while_running() {
    let mut queue = Queue::default();
    let waiting = queue.push(item("a", "one.txt"));
    assert!(queue.progress(waiting.id, 5, Some(10)).is_none());
    let (job, _) = queue.take_next("a").expect("取れない");

    let moved = queue.progress(job.id, 5, Some(20)).expect("控えていない");

    assert_eq!((moved.done, moved.total), (5, Some(20)));
    // 大きさが分からない知らせで、分かっていた大きさを消さない。
    let later = queue.progress(job.id, 7, None).expect("控えていない");
    assert_eq!((later.done, later.total), (7, Some(20)));
}

#[test]
fn a_finished_item_carries_its_size_or_its_reason() {
    let mut queue = Queue::default();
    queue.push(item("a", "one.txt"));
    queue.push(item("a", "two.txt"));
    let (one, _) = queue.take_next("a").expect("取れない");
    let (two, _) = queue.take_next("a").expect("取れない");

    let done = queue.settle(one.id, Settled::Done(42)).expect("行が無い");
    let failed = queue
        .settle(
            two.id,
            Settled::Failed(ScreenFailure::of("permissionDenied")),
        )
        .expect("行が無い");

    assert_eq!(
        (done.state, done.done, done.total),
        (Phase::Done, 42, Some(42))
    );
    assert_eq!(failed.state, Phase::Failed);
    assert_eq!(failed.failure.map(|f| f.code), Some("permissionDenied"));
}

#[test]
fn clearing_keeps_what_waits_and_what_runs() {
    let mut queue = Queue::default();
    queue.push(item("a", "done.txt"));
    queue.push(item("a", "running.txt"));
    queue.push(item("a", "waiting.txt"));
    let (done, _) = queue.take_next("a").expect("取れない");
    queue.settle(done.id, Settled::Done(1));
    queue.take_next("a").expect("取れない");

    let left = queue.clear_finished();

    let names: Vec<&str> = left.iter().map(|view| view.name.as_str()).collect();
    assert_eq!(names, ["running.txt", "waiting.txt"]);
}

#[test]
fn finished_items_are_capped_and_the_oldest_go_first() {
    let mut queue = Queue::default();
    for n in 0..MAX_FINISHED_KEPT + 3 {
        queue.push(item("a", &format!("f{n}")));
        let (job, _) = queue.take_next("a").expect("取れない");
        queue.settle(job.id, Settled::Done(1));
    }
    queue.push(item("a", "still-waiting"));

    let all = queue.list();

    assert_eq!(all.len(), MAX_FINISHED_KEPT + 1);
    assert_eq!(all[0].name, "f3");
    assert_eq!(all.last().map(|view| view.state), Some(Phase::Waiting));
}

#[test]
fn the_gate_lets_at_most_ten_through_per_second() {
    let mut gate = ProgressGate::default();
    let start = Instant::now();

    // 1 秒のあいだに、1 ミリ秒おきに 1000 回届いたとする。
    let passed = (0..1000u64)
        .filter(|ms| gate.passes(start + Duration::from_millis(*ms)))
        .count();

    assert_eq!(passed, 10);
}

#[test]
fn what_the_screen_receives_is_spelled_the_way_the_screen_reads_it() {
    let mut queue = Queue::default();
    let view = queue.push(NewItem {
        direction: Way::Down,
        total: None,
        ..item("a", "one.txt")
    });

    let json = serde_json::to_value(&view).expect("JSON にできない");

    assert_eq!(json["remoteDir"], "/srv/app");
    assert_eq!(json["direction"], "down");
    assert_eq!(json["state"], "waiting");
    assert!(json["total"].is_null());
    assert!(json["failure"].is_null());
    assert!(json.get("local").is_none(), "手元のパスを画面へ渡している");
}

// --- 係の仕事（1 件ずつ動かす） ------------------------------------------------

#[tokio::test]
async fn one_connection_moves_one_item_at_a_time_in_order() {
    let queue = shared();
    for name in ["one.txt", "two.txt", "three.txt"] {
        locked(&queue).push(item("a", name));
    }
    assert!(locked(&queue).claim_worker("a"));
    let (tell, _seen) = told();
    let moving = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let order = Arc::new(Mutex::new(Vec::new()));

    let mover = {
        let (moving, most, order) = (Arc::clone(&moving), Arc::clone(&most), Arc::clone(&order));
        move |job: Job, _watch: TransferWatch| {
            let (moving, most, order) =
                (Arc::clone(&moving), Arc::clone(&most), Arc::clone(&order));
            async move {
                most.fetch_max(moving.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                order.lock().expect("毒").push(job.name);
                moving.fetch_sub(1, Ordering::SeqCst);
                Settled::Done(10)
            }
        }
    };
    drain(Arc::clone(&queue), "a".to_owned(), mover, tell).await;

    assert_eq!(
        most.load(Ordering::SeqCst),
        1,
        "同じ接続で 2 件が同時に動いた"
    );
    assert_eq!(
        *order.lock().expect("毒"),
        ["one.txt", "two.txt", "three.txt"]
    );
    assert!(states(&queue)
        .iter()
        .all(|(_, state)| *state == Phase::Done));
    assert!(
        locked(&queue).claim_worker("a"),
        "終わったのに係が降りていない"
    );
}

#[tokio::test]
async fn a_failure_does_not_stop_the_items_behind_it() {
    let queue = shared();
    locked(&queue).push(item("a", "broken.txt"));
    locked(&queue).push(item("a", "fine.txt"));
    locked(&queue).claim_worker("a");
    let (tell, _seen) = told();

    let mover = |job: Job, _watch: TransferWatch| async move {
        if job.name == "broken.txt" {
            Settled::Failed(ScreenFailure::of("noSuchPath"))
        } else {
            Settled::Done(10)
        }
    };
    drain(Arc::clone(&queue), "a".to_owned(), mover, tell).await;

    assert_eq!(
        states(&queue),
        [
            ("broken.txt".to_owned(), Phase::Failed),
            ("fine.txt".to_owned(), Phase::Done)
        ]
    );
}

#[tokio::test]
async fn the_screen_hears_running_then_the_end_and_progress_is_thinned() {
    let queue = shared();
    locked(&queue).push(item("a", "big.bin"));
    locked(&queue).claim_worker("a");
    let (tell, seen) = told();

    // 区切りが 1000 回、間を置かずに届く。
    let mover = |_job: Job, watch: TransferWatch| async move {
        for done in 1..=1000u64 {
            watch.report(done, Some(1000));
        }
        Settled::Done(1000)
    };
    drain(Arc::clone(&queue), "a".to_owned(), mover, tell).await;

    let seen = seen.lock().expect("毒").clone();
    let first = seen.first().expect("何も知らせていない");
    let last = seen.last().expect("何も知らせていない");
    assert_eq!((first.state, first.done), (Phase::Running, 0));
    assert_eq!(
        (last.state, last.done, last.total),
        (Phase::Done, 1000, Some(1000))
    );
    // 始まり・終わりのほかに届く進み具合は、一瞬で終わる転送ならほんの数回。
    assert!(seen.len() <= 5, "間引けていない: {} 回", seen.len());
}

#[tokio::test]
async fn a_cancel_while_moving_reaches_the_mover_and_ends_as_cancelled() {
    let queue = shared();
    let running = locked(&queue).push(item("a", "big.bin"));
    let waiting = locked(&queue).push(item("a", "next.bin"));
    locked(&queue).claim_worker("a");
    let (tell, seen) = told();

    let mover = {
        let queue = Arc::clone(&queue);
        move |job: Job, _watch: TransferWatch| {
            let queue = Arc::clone(&queue);
            async move {
                // 動いている最中に、人が［全部取り消す］を押した。
                let told_now = locked(&queue).cancel_all();
                assert_eq!(
                    told_now.len(),
                    1,
                    "待ちの 1 件だけが、その場で取り消しになる"
                );
                job.cancel.cancelled().await;
                Settled::Cancelled
            }
        }
    };
    drain(Arc::clone(&queue), "a".to_owned(), mover, tell).await;

    assert_eq!(
        states(&queue),
        [
            ("big.bin".to_owned(), Phase::Cancelled),
            ("next.bin".to_owned(), Phase::Cancelled)
        ]
    );
    let seen = seen.lock().expect("毒").clone();
    let last = seen.last().expect("何も知らせていない");
    assert_eq!((last.id, last.state), (running.id, Phase::Cancelled));
    assert!(
        seen.iter().all(|view| view.id != waiting.id),
        "係は、動かしていない行のことを知らせない（知らせるのは命令の側）"
    );
}

#[tokio::test]
async fn two_connections_do_not_wait_for_each_other() {
    let queue = shared();
    locked(&queue).push(item("a", "slow.bin"));
    locked(&queue).push(item("b", "quick.bin"));
    locked(&queue).claim_worker("a");
    locked(&queue).claim_worker("b");
    let (tell, _seen) = told();
    let release = CancelFlag::new();

    // 接続 a の 1 件は、合図があるまで終わらない。
    let slow = {
        let release = release.clone();
        move |_job: Job, _watch: TransferWatch| {
            let release = release.clone();
            async move {
                release.cancelled().await;
                Settled::Done(10)
            }
        }
    };
    let on_a = tokio::spawn(drain(
        Arc::clone(&queue),
        "a".to_owned(),
        slow,
        Arc::clone(&tell),
    ));
    tokio::task::yield_now().await;
    let quick = |_job: Job, _watch: TransferWatch| async { Settled::Done(10) };
    drain(Arc::clone(&queue), "b".to_owned(), quick, tell).await;

    assert_eq!(
        states(&queue),
        [
            ("slow.bin".to_owned(), Phase::Running),
            ("quick.bin".to_owned(), Phase::Done)
        ]
    );
    release.cancel();
    on_a.await.expect("パニック");
}
