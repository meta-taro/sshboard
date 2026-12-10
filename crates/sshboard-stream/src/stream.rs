//! 1 本の出力を、面ごとに違う形で配る。
//!
//! **同じ出力を 2 回実行しない。**`tail -f` を 2 本流すのは
//! 「裏で見えないセッションを張らない」（PRD §4-1）に反する。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::broadcast;

use crate::mask::{Masks, ECHO_WINDOW};
use crate::plain::PlainFilter;

/// 追いつかない購読者を切るまでの猶予。
const CHANNEL_CAPACITY: usize = 1024;

/// 素のテキストを保持しておく上限（バイト）。
///
/// **なぜ要るか**: MCP は途中から尋ねてくる。購読していなかった分が消えていると
/// `read_log` が空を返す。**なぜ上限が要るか**: `tail -f` は何時間も流れる。
pub const PLAIN_TAIL_LIMIT: usize = 64 * 1024;

/// 直近の生の出力を保持しておく上限（バイト）。
///
/// **なぜ要るか**（D60・2026-10-02）: 端末が接続ごとに持てるようになったので、
/// 人がタブを戻したとき、**画面はその接続の続きを描き直さなければなりません。**
/// 素（`PLAIN_TAIL_LIMIT`）では色もカーソルも落ちていて、描き直せません。
///
/// **なぜ素より大きいか**: エスケープが混ざるので、同じ見た目でも嵩みます。
pub const RAW_TAIL_LIMIT: usize = 256 * 1024;

/// 止まっているのに流そうとした。
#[derive(Debug, PartialEq, Eq)]
pub struct StreamStopped;

impl std::fmt::Display for StreamStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "この出力は止められています")
    }
}

impl std::error::Error for StreamStopped {}

/// 生（GUI 向け）と素（MCP 向け）を、1 回の `push` で同時に配る。
pub struct OutputStream {
    raw: broadcast::Sender<Vec<u8>>,
    plain: broadcast::Sender<String>,
    filter: Mutex<PlainFilter>,
    /// 直近の素のテキスト。**上限を超えたら古い方から捨てる。**
    plain_tail: Mutex<String>,
    /// 直近の生の出力。**画面を描き直すためだけに持ちます。**
    raw_tail: Mutex<Vec<u8>>,
    stopped: AtomicBool,
    /// **打ち込んだ秘密**（保存したパスワード）。出力に混ざったら、印に置き換えます。
    masks: Mutex<Masks>,
    /// 秘密を 1 つでも覚えているか。**覚えていなければ、出力には一切触りません。**
    masking: AtomicBool,
}

impl OutputStream {
    pub fn new() -> Self {
        let (raw, _) = broadcast::channel(CHANNEL_CAPACITY);
        let (plain, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self {
            raw,
            plain,
            filter: Mutex::new(PlainFilter::new()),
            plain_tail: Mutex::new(String::new()),
            raw_tail: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            masks: Mutex::new(Masks::default()),
            masking: AtomicBool::new(false),
        }
    }

    /// **これから打ち込む秘密を覚える。**以後、この出力に混ざったら印（[`crate::MASK`]）に変えます。
    ///
    /// **打つ前に呼びます**（打ってからでは、返ってきた字が先に流れます）。
    /// 生にも素にも、流す分にも溜めた分にも効きます。塊の境目で割れていても同じです。
    pub fn mask(&self, secret: &str) {
        self.mask_for(secret, ECHO_WINDOW);
    }

    /// 同じものを、**打った直後に末尾を止める長さ**を決めて。
    ///
    /// `Duration::ZERO` なら、流す分は止めません（溜めた分は、いつも見直します）。
    pub fn mask_for(&self, secret: &str, echo_window: Duration) {
        let mut masks = self.masks();
        masks.remember(secret.as_bytes(), echo_window, Instant::now());
        self.masking.store(!masks.is_empty(), Ordering::SeqCst);
    }

    fn masks(&self) -> std::sync::MutexGuard<'_, Masks> {
        // 毒されても止めません。ここで諦めると、以後の出力が伏せられずに流れます。
        self.masks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// GUI 向け。**ANSI を落とさない。**
    pub fn subscribe_raw(&self) -> broadcast::Receiver<Vec<u8>> {
        self.raw.subscribe()
    }

    /// MCP 向け。**ANSI が 1 つも混ざらない。**
    pub fn subscribe_plain(&self) -> broadcast::Receiver<String> {
        self.plain.subscribe()
    }

    /// チャンクを 1 つ流す。**両方の面へ同時に出る。**
    ///
    /// 購読者が 0 でも失敗にしない。画面を閉じていても MCP 側は流れ続ける（逆も同じ）。
    pub fn push(&self, chunk: &[u8]) -> Result<(), StreamStopped> {
        if self.is_stopped() {
            return Err(StreamStopped);
        }

        // **秘密を覚えているときだけ、流す前に印へ変える。**覚えていなければ素通しです。
        let masking = self.masking.load(Ordering::SeqCst);
        let masked;
        let chunk = if masking {
            masked = self.masks().live(chunk, Instant::now());
            if masked.is_empty() {
                // 秘密の頭かもしれない末尾だけだった。続きが届くまで流しません。
                return Ok(());
            }
            masked.as_slice()
        } else {
            chunk
        };

        self.emit(chunk, masking);
        Ok(())
    }

    /// **覚えた秘密を全部忘れる**（端末を閉じた・人が AI を止めた）。
    ///
    /// 以後の出力は置き換えません。**すでに置き換えた分は、そのまま**です。
    /// 流さずに止めていた末尾があれば、ここで流します。
    pub fn forget_masks(&self) {
        let held = self.masks().forget();
        self.masking.store(false, Ordering::SeqCst);
        if !held.is_empty() && !self.is_stopped() {
            self.emit(&held, false);
        }
    }

    /// 1 塊を、生と素の両方へ出して溜める。
    fn emit(&self, chunk: &[u8], masking: bool) {
        // 生を先に出す。人が見ている面を待たせない。
        let _ = self.raw.send(chunk.to_vec());
        self.remember_raw(chunk, masking);

        // フィルタが panic することは無いが、仮に毒されても止めない。
        // ここで諦めると、以後 MCP 側だけが黙って死ぬ。
        let mut filter = self
            .filter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let text = filter.push(chunk);
        drop(filter);
        // 色などを挟んで届いた秘密は、生では続いていなくても、素では続きます。
        let text = if masking {
            self.masks().text(text)
        } else {
            text
        };

        // 空文字を送らない。エスケープだけのチャンクで購読者を起こさない。
        if !text.is_empty() {
            self.remember(&text, masking);
            let _ = self.plain.send(text);
        }
    }

    /// 人が止める（PRD §4-3）。**以後の `push` は拒否される。**
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// 止めたあと、**人が同じセッションで続きをやる**（PRD §4-3）。
    ///
    /// **止めたら二度と流せない、にしないこと。**それは「止められる」ではなく
    /// 「壊れる」であり、人が続けられない。
    /// 既に流れた分は消さない。**消すと、何が起きたか追えなくなる。**
    pub fn resume(&self) {
        self.stopped.store(false, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// 直近の素のテキスト。**ANSI は 1 つも混ざらない。**
    pub fn plain_tail(&self) -> String {
        self.plain_tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// 直近の生の出力。**エスケープがそのまま入っています。**
    ///
    /// 画面を描き直すためのものです。**AI へ渡すのは素（`plain_tail`）の方**で、
    /// 生を渡すと、読む側がエスケープを解く羽目になります。
    pub fn raw_tail(&self) -> Vec<u8> {
        self.raw_tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn remember_raw(&self, chunk: &[u8], masking: bool) {
        let mut tail = self
            .raw_tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tail.extend_from_slice(chunk);
        if masking {
            // **塊の境目で割れて届いた秘密を、つながった所で伏せる。**
            self.masks().settle_bytes(&mut tail, chunk.len());
        }

        if tail.len() <= RAW_TAIL_LIMIT {
            return;
        }
        // **バイト列なので、文字の境目は見ません。**
        // 途中で切れたエスケープは xterm.js が読み飛ばします（1 行崩れるだけ）。
        let cut = tail.len() - RAW_TAIL_LIMIT;
        tail.drain(..cut);
    }

    fn remember(&self, text: &str, masking: bool) {
        let mut tail = self
            .plain_tail
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        tail.push_str(text);
        if masking {
            self.masks().settle_text(&mut tail, text.len());
        }

        if tail.len() <= PLAIN_TAIL_LIMIT {
            return;
        }

        // 文字の途中で切らない。`is_char_boundary` が真になるところまで前へ送る。
        let mut cut = tail.len() - PLAIN_TAIL_LIMIT;
        while cut < tail.len() && !tail.is_char_boundary(cut) {
            cut += 1;
        }
        tail.drain(..cut);
    }
}

impl Default for OutputStream {
    fn default() -> Self {
        Self::new()
    }
}
