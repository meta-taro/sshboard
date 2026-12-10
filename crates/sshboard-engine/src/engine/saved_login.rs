//! **保存したパスワードを、AI が読まずに使う。**
//!
//! AI が握っている端末がパスワードを聞いてきたとき、人が毎回打ちに来なくて済むように、
//! パスワード管理に入っている 1 件を、**実行体が直接その端末へ打ちます。**
//! AI に渡るのは「打った／打たなかった」だけで、中身も長さも渡りません。
//!
//! # 守っていること
//!
//! - **使うたびに、人が画面で確かめる。**題と、打つ先（接続と端末）が出ます。
//!   「今後も許可」はありません。
//! - **問いは、呼びが待っているあいだだけ出ます。**答えが無いまま呼びが戻ったら、
//!   問いも下ろします —— あとから押されたとき、端末が別の場面になっているかもしれないためです。
//! - **入れ物が閉じていたら、打ちません。**画面の人が、その場で開けます。
//! - **出先から**は、パスワード用の 6 桁（実行用・登録用とは別の種）で。
//!   ただし、入れ物が机の機械で開いている間だけです。6 桁は入れ物を開けません。
//! - 打つ前に、その端末の出力へ「この字を伏せる」と覚えさせます（返ってきた字が出ないように）。
//! - 帯には、どの題を・どこへ・誰の許可で、だけを残します。**中身は残しません。**
//!
//! # 限り
//!
//! 端末を握っている側は、相手の機械に字を**変えた形で**出させることができます。
//! 伏せるのは、打った字がそのまま返ってきた分だけです。
//! だから、人に確かめてもらう窓に「端末がパスワードを聞いている所か」を出します。

use std::sync::Arc;

use sshboard_band::Actor;
use sshboard_diag::Stage;
use sshboard_ssh::Console;
use sshboard_stream::OutputStream;
use tokio::sync::oneshot;
use tokio::time::{Duration, Instant};

use super::remote::RemotePurpose;
use super::saved_login_guard::{asks_for_a_password, away_contents, Hold};
use super::Engine;
use crate::error::EngineError;
use crate::saved_login::{LoginRefusal, LoginSecret, SavedLogins};

/// 窓に出す「端末の最後の行」の長さ（字数）。長い行は頭を落とします。
const LAST_LINE_CHARS: usize = 160;

/// どこへ打つか（頼む側が言う形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginTarget {
    /// AI が握っている端末。番号が最優先。無ければ接続の名前、それも無ければ、いまの宛先。
    Console {
        id: Option<u64>,
        on: Option<String>,
        /// 打ったあとに Enter も打つか。
        submit: bool,
    },
    /// いま画面に出ている、**パスワード待ちの操作の問い**。
    Operation,
}

/// 窓に出す「打つ先」の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LoginTargetKind {
    Console,
    Operation,
}

/// **AI が保存したパスワードを使いたいと言っている。**人が答えるまで、画面に出ます。
///
/// **パスワードも、その長さも、ユーザー名も入りません。**
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginUseAsk {
    /// **この問いの番号。**アプリが動いているあいだ、同じ番号は 2 度出ません。
    ///
    /// 人の答えは、この番号と一緒に返ります。問いが入れ替わったあとに届いた答えを、
    /// 別の問いの答えにしないためです。
    pub ask_id: u64,
    /// 使う項目の題。
    pub title: String,
    pub target: LoginTargetKind,
    /// 打つ先の接続（識別子だけ）。
    pub connection: String,
    /// 端末の番号（端末へ打つとき）。
    pub console: Option<u64>,
    /// 操作の識別子（操作の問いに答えるとき）。
    pub operation: Option<String>,
    /// その操作が実際に打つ文字列（操作の問いに答えるとき）。
    pub runs: Option<String>,
    /// 打ったあとに Enter も打つか。
    pub submit: bool,
    /// **端末の最後の行。**パスワードを聞いている所かを、人が見て確かめるため。
    pub last_line: Option<String>,
}

/// 誰の許可で使うか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginApproval {
    /// 画面に問いを出して、人が押すのを `how_long` まで待つ。
    Screen { how_long: Duration },
    /// 出先の人が打ち返した、**パスワード用の 6 桁**と、読んだ文の指紋。
    Away {
        code: String,
        fingerprint: String,
        unix_secs: u64,
    },
}

/// **出先の人が読む文と、その指紋**（[`Engine::away_login_preview`]）。
///
/// 文は「どの題を・どこへ・Enter を押すか」。指紋は、人のスマホと同じ種で文から作る 4 文字です。
/// 人は 6 桁と一緒に指紋を打ち返し、合わなければ打ちません（読んだあとで頼みが変わった）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AwayLoginPreview {
    pub contents: String,
    pub fingerprint: String,
}

/// 誰が許可したか（帯と、AI への返事に出します）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LoginApprovedBy {
    Screen,
    Away,
}

/// 使った結果。**中身に触れるものは入りません。**
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginUsed {
    pub title: String,
    pub target: LoginTargetKind,
    pub connection: String,
    pub console: Option<u64>,
    pub operation: Option<String>,
    /// Enter も打ったか。
    pub submitted: bool,
    pub approved_by: LoginApprovedBy,
}

/// 確かめ終えた打ち先。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolved {
    Console {
        id: u64,
        connection: String,
        submit: bool,
    },
    Operation {
        id: String,
        connection: String,
        runs: String,
    },
}

impl Resolved {
    fn connection(&self) -> &str {
        match self {
            Resolved::Console { connection, .. } | Resolved::Operation { connection, .. } => {
                connection
            }
        }
    }

    /// 帯と診断に書く「どこへ」。
    fn described(&self) -> String {
        match self {
            Resolved::Console { id, connection, .. } => format!("端末 #{id}（{connection}）"),
            Resolved::Operation { id, connection, .. } => {
                format!("操作 `{id}` のパスワード（{connection}）")
            }
        }
    }
}

/// **問いは、待っている呼びと一緒に消える。**時間切れでも、取り消しでも。
struct AskOnScreen<'a>(&'a Engine);

impl Drop for AskOnScreen<'_> {
    fn drop(&mut self) {
        self.0.login_use_request.send_replace(None);
        if let Ok(mut waiting) = self.0.login_use_answer.try_lock() {
            *waiting = None;
        }
    }
}

fn refused(reason: impl Into<String>) -> EngineError {
    EngineError::SavedLoginRefused {
        reason: reason.into(),
    }
}

/// 出先の 6 桁の断りを、この口の断りへ（「問いは画面に残っています」は、ここでは当たらない）。
fn away_refused(error: EngineError) -> EngineError {
    match error {
        EngineError::RemoteApprovalRefused { reason } => {
            EngineError::SavedLoginAwayRefused { reason }
        }
        other => other,
    }
}

/// 端末の最後の、空でない 1 行（長ければ頭を落とす）。
fn last_line_of(tail: &str) -> Option<String> {
    let line = tail.lines().rev().find(|line| !line.trim().is_empty())?;
    let chars: Vec<char> = line.chars().collect();
    let from = chars.len().saturating_sub(LAST_LINE_CHARS);
    Some(chars[from..].iter().collect())
}

impl Engine {
    /// パスワード管理の入れ物を繋ぐ。**アプリが起動のときに 1 回だけ呼びます。**
    ///
    /// 繋がれていなければ、題の一覧も、使う口も「使えません」と断ります。
    pub fn set_saved_logins(&self, logins: Arc<dyn SavedLogins>) {
        // 2 回目は捨てます（入れ物をあとから差し替えさせない）。
        let _ = self.logins.set(logins);
    }

    fn saved_logins(&self) -> Result<Arc<dyn SavedLogins>, EngineError> {
        self.logins.get().cloned().ok_or_else(|| {
            refused("この sshboard には、パスワード管理が繋がれていません（デスクトップアプリから使います）")
        })
    }

    /// **保存した項目の題だけ。**入れ物が閉じていても読めます。
    ///
    /// ユーザー名・URL・メモ・パスワード・その長さは、ここからは出ません。
    pub async fn saved_login_titles(&self) -> Result<Vec<String>, EngineError> {
        let logins = self.saved_logins()?;
        tokio::task::spawn_blocking(move || logins.titles())
            .await
            .map_err(|error| self.login_store_failed(error))?
            .map_err(|error| self.login_store_failed(error))
    }

    /// いま画面に出ている「保存したパスワードを使ってよいか」の問い。
    pub fn login_use_request(&self) -> Option<LoginUseAsk> {
        self.login_use_request.borrow().clone()
    }

    pub fn subscribe_login_use_request(&self) -> tokio::sync::watch::Receiver<Option<LoginUseAsk>> {
        self.login_use_request.subscribe()
    }

    /// **人が答える。答えられるのは人だけ。**
    ///
    /// 「使う」と答えても、**入れ物が閉じていたら通しません**（問いは残します。
    /// 人はその場で開けて、もう一度押せます）。
    ///
    /// **答えは、問いの番号と一緒に受けます。**いま出ている問いの番号と違えば、何もしません ——
    /// 前の問いが時間切れで下り、AI が別の問いを出した直後に、前の窓で押された答えが届くことがあります。
    /// 番号を見ないと、人が読んだものとは別の題・別の端末に「使う」が効きます。
    ///
    /// # Errors
    ///
    /// - AI が答えようとした: [`EngineError::ConsoleApprovalNeeded`]
    /// - 問いが入れ替わっている・もう無い: [`EngineError::SavedLoginAskChanged`]
    /// - 入れ物が閉じている: [`EngineError::SavedLoginLocked`]
    pub async fn answer_login_use(
        &self,
        actor: Actor,
        ask_id: u64,
        allow: bool,
    ) -> Result<(), EngineError> {
        if actor != Actor::Human {
            // **AI が自分で許可できたら、確かめる意味がありません。**
            return Err(EngineError::ConsoleApprovalNeeded);
        }
        if !self.login_ask_is(ask_id) {
            return Err(EngineError::SavedLoginAskChanged);
        }
        if allow && !self.logins_unlocked().await? {
            return Err(EngineError::SavedLoginLocked);
        }
        let mut waiting = self.login_use_answer.lock().await;
        // **開いているかを確かめているあいだに、問いが入れ替わっていないか。**
        if !self.login_ask_is(ask_id) {
            return Err(EngineError::SavedLoginAskChanged);
        }
        let waiting = waiting.take();
        self.login_use_request.send_replace(None);
        if let Some(waiting) = waiting {
            // 待っていた呼びがもう居なければ、何も起きません（打ちません）。
            let _ = waiting.send(allow);
        }
        Ok(())
    }

    /// いま出ている問いが、その番号のものか。
    fn login_ask_is(&self, ask_id: u64) -> bool {
        self.login_use_request
            .borrow()
            .as_ref()
            .is_some_and(|asked| asked.ask_id == ask_id)
    }

    /// **［AI を止める］。**出ている問いを、どれであっても断って下ろし、
    /// 出力に覚えさせた「伏せる字」も忘れます（止めたあとまで控えを持たない）。
    pub(super) async fn stop_saved_logins(&self) {
        let waiting = self.login_use_answer.lock().await.take();
        self.login_use_request.send_replace(None);
        if let Some(waiting) = waiting {
            let _ = waiting.send(false);
        }
        let consoles: Vec<Arc<OutputStream>> = {
            let slot = self.console.lock().await;
            slot.facts()
                .iter()
                .filter_map(|facts| slot.by_id(facts.id))
                .filter_map(|open| open.stream.clone())
                .collect()
        };
        let connections: Vec<Arc<OutputStream>> =
            self.streams.lock().await.values().cloned().collect();
        for stream in consoles.iter().chain(connections.iter()) {
            stream.forget_masks();
        }
    }

    /// **人が画面で何か操作した。**続けて断られて止めていた口を、解きます。
    pub(super) async fn login_person_acted(&self) {
        self.login_declines.lock().await.person_acted();
    }

    /// 入れ物が読めなかった。**詳しい理由は診断にだけ書き、AI へは決まった文を返します**
    /// （OS のストアの言い分に、項目の名前や置き場所が混ざることがあるため）。
    fn login_store_failed(&self, detail: impl std::fmt::Display) -> EngineError {
        self.diag.error(
            Stage::Exec,
            None,
            format!("パスワード管理を読めません: {detail}"),
            "OS の資格情報ストアが開けるか、画面の「パスワード」で確かめてください",
        );
        refused(
            "パスワード管理を読めませんでした（OS の資格情報ストアの側の理由です）。\
             詳しい理由は、人の画面の「診断」に出ています。人に見てもらってください",
        )
    }

    async fn logins_unlocked(&self) -> Result<bool, EngineError> {
        let logins = self.saved_logins()?;
        tokio::task::spawn_blocking(move || logins.is_unlocked())
            .await
            .map_err(|error| self.login_store_failed(error))
    }

    /// **保存したパスワードを、AI が握っている先へ打つ。**AI には中身を返しません。
    ///
    /// 見る順は、題 → 打つ先 → 許可（画面の人か、出先の 6 桁）→ もう一度打つ先 → 打つ。
    /// 許可を待つあいだに握りが変わっていたら、打ちません。
    ///
    /// # Errors
    ///
    /// - 題が無い・重なっている: [`EngineError::SavedLoginUnknown`] / [`EngineError::SavedLoginAmbiguous`]
    /// - 打つ先が無い・AI が握っていない: 端末の断り、または [`EngineError::SavedLoginRefused`]
    /// - 人が断った: [`EngineError::SavedLoginDeclined`]
    /// - 時間内に答えが無い: [`EngineError::SavedLoginNoAnswer`]（問いは下ろします）
    /// - 入れ物が閉じている: [`EngineError::SavedLoginLocked`]
    /// - 出先の 6 桁が通らない: [`EngineError::SavedLoginAwayRefused`]
    pub async fn use_saved_login(
        &self,
        title: &str,
        target: LoginTarget,
        approval: LoginApproval,
    ) -> Result<LoginUsed, EngineError> {
        let logins = self.saved_logins()?;
        let title = title.trim().to_owned();
        self.known_title(&logins, &title).await?;
        let resolved = self.resolve_login_target(&target).await?;
        self.refuse_if_held(&title, &resolved).await?;

        let approved_by = match approval {
            LoginApproval::Away {
                code,
                fingerprint,
                unix_secs,
            } => {
                self.approve_login_from_away(&title, &resolved, &code, &fingerprint, unix_secs)
                    .await?;
                LoginApprovedBy::Away
            }
            LoginApproval::Screen { how_long } => {
                self.ask_login_use(&title, &resolved, how_long).await?;
                LoginApprovedBy::Screen
            }
        };

        // **待っているあいだに、打つ先が変わっていないか。**人が端末を取り返していたら打ちません。
        if self.resolve_login_target(&target).await.ok().as_ref() != Some(&resolved) {
            self.diag.warn(
                Stage::Exec,
                Some(resolved.connection()),
                "保存したパスワードを打ちませんでした（許可を待つあいだに、打つ先が変わりました）",
            );
            return Err(refused(
                "許可を待つあいだに、打つ先が変わりました（人が端末を取り返したか、問いが消えました）。打っていません",
            ));
        }

        let secret = self.reveal_login(&logins, &title).await?;
        self.feed_login(&title, &resolved, secret).await?;
        self.login_declines.lock().await.used();
        Ok(self.record_login_use(title, &resolved, approved_by))
    }

    /// **出先の人に読んでもらう文と、その指紋。**何も打たず、6 桁にも触りません。
    ///
    /// 出先から使える条件（端末であること・パスワード用の項目があること・
    /// 端末がパスワードを聞いていること・入れ物が開いていること）を、ここで全部確かめます。
    /// 通らない頼みのために、人に 6 桁を読ませないためです。
    ///
    /// # Errors
    ///
    /// [`Self::use_saved_login`] の、6 桁より手前の断りと同じ。
    pub async fn away_login_preview(
        &self,
        title: &str,
        target: LoginTarget,
    ) -> Result<AwayLoginPreview, EngineError> {
        let logins = self.saved_logins()?;
        let title = title.trim().to_owned();
        self.known_title(&logins, &title).await?;
        let resolved = self.resolve_login_target(&target).await?;
        self.refuse_if_held(&title, &resolved).await?;
        let key = self.away_login_ready(&resolved).await?;
        let contents = Self::away_login_contents(&title, &resolved);
        let fingerprint = key.fingerprint(&contents);
        Ok(AwayLoginPreview {
            contents,
            fingerprint,
        })
    }

    fn away_login_contents(title: &str, resolved: &Resolved) -> String {
        let submit = matches!(resolved, Resolved::Console { submit: true, .. });
        away_contents(title, &resolved.described(), submit)
    }

    /// 断られたばかりの頼み・続けて断られて止めている口なら、ここで断る。**問いを出す前に。**
    async fn refuse_if_held(&self, title: &str, resolved: &Resolved) -> Result<(), EngineError> {
        let hold =
            self.login_declines
                .lock()
                .await
                .hold(title, &resolved.described(), Instant::now());
        match hold {
            None => Ok(()),
            Some(Hold::Declined { secs_left }) => Err(refused(format!(
                "この頼み（「{title}」を {} へ）は、さっき人に断られました。あと {secs_left} 秒は出し直せません。\
                 **同じ問いを繰り返さないでください** —— 人が使ってよいと言ったときだけ、時間を置いて呼び直してください",
                resolved.described()
            ))),
            Some(Hold::Paused { secs_left }) => Err(refused(format!(
                "保存したパスワードを使う頼みが続けて断られたので、この口を止めています（あと {secs_left} 秒）。\
                 人が画面で何か操作すれば解けます。**問いを出し直さず、人に、何が要るのかを言葉で伝えてください**"
            ))),
        }
    }

    /// その題が、ちょうど 1 件あること。**閉じていても確かめられます**（題は開けずに読める）。
    async fn known_title(
        &self,
        logins: &Arc<dyn SavedLogins>,
        title: &str,
    ) -> Result<(), EngineError> {
        let logins = Arc::clone(logins);
        let titles = tokio::task::spawn_blocking(move || logins.titles())
            .await
            .map_err(|error| self.login_store_failed(error))?
            .map_err(|error| self.login_store_failed(error))?;
        match titles.iter().filter(|held| held.trim() == title).count() {
            0 => Err(EngineError::SavedLoginUnknown {
                title: title.to_owned(),
            }),
            1 => Ok(()),
            count => Err(EngineError::SavedLoginAmbiguous {
                title: title.to_owned(),
                count,
            }),
        }
    }

    async fn resolve_login_target(&self, target: &LoginTarget) -> Result<Resolved, EngineError> {
        match target {
            LoginTarget::Console { id, on, submit } => {
                self.resolve_login_console(*id, on.as_deref(), *submit)
                    .await
            }
            LoginTarget::Operation => self.resolve_login_operation(),
        }
    }

    /// **AI が握っていて、シェルの立っている端末**だけ。人の端末へは打ちません。
    async fn resolve_login_console(
        &self,
        id: Option<u64>,
        on: Option<&str>,
        submit: bool,
    ) -> Result<Resolved, EngineError> {
        let id = match id {
            Some(id) => id,
            None => {
                let Some(connection) = self.console_where(on).await else {
                    return Err(EngineError::ConsoleNotOpen);
                };
                let mine = self.console.lock().await.held_by_on(&connection, Actor::Ai);
                match mine {
                    Some(id) => id,
                    None => return Err(self.no_ai_console_on(&connection).await),
                }
            }
        };
        let slot = self.console.lock().await;
        let Some(here) = slot.by_id(id).filter(|here| here.is_up()) else {
            return Err(EngineError::ConsoleNotOpen);
        };
        if here.holder != Actor::Ai {
            return Err(super::held_by(here.holder));
        }
        Ok(Resolved::Console {
            id,
            connection: here.connection.clone(),
            submit,
        })
    }

    /// その接続に、AI の握る端末が 1 本に決まらなかった理由。
    async fn no_ai_console_on(&self, connection: &str) -> EngineError {
        let slot = self.console.lock().await;
        let up: Vec<_> = slot
            .on(connection)
            .into_iter()
            .filter(|open| open.is_up())
            .collect();
        let mine = up.iter().filter(|open| open.holder == Actor::Ai).count();
        match (up.len(), mine) {
            (0, _) => EngineError::ConsoleNotOpen,
            (_, 0) => super::held_by(Actor::Human),
            (_, many) => EngineError::ConsoleAmbiguous { open: many },
        }
    }

    /// **AI が立てた、パスワード待ちの操作の問い**だけ。
    fn resolve_login_operation(&self) -> Result<Resolved, EngineError> {
        let Some(asked) = self.operation_request.borrow().clone() else {
            return Err(refused(
                "いま、パスワードを待っている操作の問いがありません。先に run_operation を呼び、\
                 「パスワードが要る」と返ってから使ってください",
            ));
        };
        if !asked.needs_secret {
            return Err(refused(format!(
                "操作 {} の問いは、パスワードを求めていません。人が画面で許可するのを待ってください",
                asked.id
            )));
        }
        if asked.asked_by != Actor::Ai {
            return Err(refused(
                "その問いは、人が自分で走らせようとして出したものです。人が自分で答えます",
            ));
        }
        Ok(Resolved::Operation {
            id: asked.id,
            connection: asked.connection,
            runs: asked.runs,
        })
    }

    /// 画面に問いを出して、人が押すのを待つ。**戻るときには、問いは下りています。**
    async fn ask_login_use(
        &self,
        title: &str,
        resolved: &Resolved,
        how_long: Duration,
    ) -> Result<(), EngineError> {
        let ask = self.login_ask(title, resolved).await;
        let ask_id = ask.ask_id;
        let (answer, answered) = oneshot::channel();
        {
            let mut waiting = self.login_use_answer.lock().await;
            if self.login_use_request.borrow().is_some() {
                return Err(refused(
                    "別の「保存したパスワードを使う」の問いが、いま画面に出ています。人が答えるのを待ってください",
                ));
            }
            *waiting = Some(answer);
            self.login_use_request.send_replace(Some(ask));
        }
        let on_screen = AskOnScreen(self);
        self.diag.info(
            Stage::Exec,
            Some(resolved.connection()),
            format!(
                "保存したパスワード「{title}」を {} へ打ってよいか、人に尋ねています",
                resolved.described()
            ),
        );
        let outcome = tokio::time::timeout(how_long, answered).await;
        drop(on_screen);
        match outcome {
            Ok(Ok(true)) => Ok(()),
            Ok(Ok(false) | Err(_)) => {
                // **断られた頼みを覚える。**すぐ出し直させないためです。
                self.login_declines.lock().await.declined(
                    title,
                    &resolved.described(),
                    Instant::now(),
                );
                self.diag.info(
                    Stage::Exec,
                    Some(resolved.connection()),
                    format!(
                        "人が、保存したパスワード「{title}」を使うことを断りました（問い #{ask_id}）"
                    ),
                );
                Err(EngineError::SavedLoginDeclined)
            }
            Err(_) => Err(EngineError::SavedLoginNoAnswer),
        }
    }

    async fn login_ask(&self, title: &str, resolved: &Resolved) -> LoginUseAsk {
        // **番号は使い回しません。**前の問いへの答えが、あとの問いに当たらないように。
        let ask_id = self
            .login_ask_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        match resolved {
            Resolved::Console {
                id,
                connection,
                submit,
            } => LoginUseAsk {
                ask_id,
                title: title.to_owned(),
                target: LoginTargetKind::Console,
                connection: connection.clone(),
                console: Some(*id),
                operation: None,
                runs: None,
                submit: *submit,
                last_line: self
                    .console_tail_of(*id)
                    .await
                    .as_deref()
                    .and_then(last_line_of),
            },
            Resolved::Operation {
                id,
                connection,
                runs,
            } => LoginUseAsk {
                ask_id,
                title: title.to_owned(),
                target: LoginTargetKind::Operation,
                connection: connection.clone(),
                console: None,
                operation: Some(id.clone()),
                runs: Some(runs.clone()),
                submit: false,
                last_line: None,
            },
        }
    }

    /// **出先の人が打ち返した、パスワード用の 6 桁と指紋で許可する。**
    ///
    /// - 打てるのは端末だけ（パスワードの要る操作は、出先からは許可しません）
    /// - **端末の最後の行が、パスワードを聞いている形であること**（出先の人には端末が見えないため）
    /// - **入れ物が、机の機械で開いている間だけ。**6 桁は入れ物を開けません
    /// - **指紋が、いまの頼み（題・打つ先・Enter）のものであること。**人が読んだあとで
    ///   頼みが変わっていたら、打ちません
    /// - 6 桁を使うのは、ほかを全部確かめたあと（通らない頼みで、数字を無駄にさせない）
    async fn approve_login_from_away(
        &self,
        title: &str,
        resolved: &Resolved,
        typed: &str,
        typed_fingerprint: &str,
        unix_secs: u64,
    ) -> Result<(), EngineError> {
        let key = self.away_login_ready(resolved).await?;
        let contents = Self::away_login_contents(title, resolved);
        if !key.fingerprint_matches(&contents, typed_fingerprint) {
            return Err(EngineError::SavedLoginAwayRefused {
                reason: "指紋が合いません。人が読んだ頼み（題・打つ先・Enter を押すか）と、いまの頼みが違うか、\
                         打ち間違いです。人に、いまの文と指紋をもう一度読んでもらってください。6 桁は使っていません"
                    .to_owned(),
            });
        }
        self.spend_login_code(typed, unix_secs, resolved).await
    }

    /// 出先から使える条件を、6 桁と指紋より手前まで確かめる。通れば、パスワード用の種。
    async fn away_login_ready(
        &self,
        resolved: &Resolved,
    ) -> Result<sshboard_credentials::OneTimeKey, EngineError> {
        let Resolved::Console { id, .. } = resolved else {
            return Err(EngineError::SavedLoginAwayRefused {
                reason: "パスワードの要る操作は、出先からは許可できません。人が机に戻って、画面で答えます"
                    .to_owned(),
            });
        };
        let key = self.login_code_usable().await?;
        let last_line = self
            .console_tail_of(*id)
            .await
            .as_deref()
            .and_then(last_line_of);
        if !asks_for_a_password(last_line.as_deref()) {
            return Err(EngineError::SavedLoginAwayRefused {
                reason:
                    "その端末の最後の行が、パスワードを聞いている形ではありません \
                         （「password」などの語が入り、「:」で終わる行だけを通します）。\
                         出先の人には端末が見えないので、聞かれていない所へは打ちません。\
                         端末がパスワードを聞いてから、もう一度呼んでください。6 桁は使っていません"
                        .to_owned(),
            });
        }
        if !self.logins_unlocked().await? {
            return Err(EngineError::SavedLoginAwayRefused {
                reason: "パスワード管理が閉じています。出先からは開けられません \
                         （6 桁は「使ってよい」の許可で、入れ物を開ける手段ではありません）。\
                         人が机に戻って画面で開けるまで、この口は使えません。6 桁は使っていません"
                    .to_owned(),
            });
        }
        Ok(key)
    }

    /// パスワード用の種が登録されていて、止まっていないこと。**6 桁には触りません。**
    async fn login_code_usable(&self) -> Result<sshboard_credentials::OneTimeKey, EngineError> {
        let mut remote = self.remote.lock().await;
        super::remote::usable_key(remote.of(RemotePurpose::Password), RemotePurpose::Password)
            .map_err(away_refused)
    }

    /// **パスワード用の 6 桁を 1 回使う。**見るのはパスワード用の種だけです。
    async fn spend_login_code(
        &self,
        typed: &str,
        unix_secs: u64,
        resolved: &Resolved,
    ) -> Result<(), EngineError> {
        let mut remote = self.remote.lock().await;
        let gate = remote.of(RemotePurpose::Password);
        self.spend_code(
            gate,
            RemotePurpose::Password,
            typed,
            unix_secs,
            "保存したパスワードを使う",
            Some(resolved.connection()),
        )
        .map_err(away_refused)
    }

    async fn reveal_login(
        &self,
        logins: &Arc<dyn SavedLogins>,
        title: &str,
    ) -> Result<LoginSecret, EngineError> {
        let logins = Arc::clone(logins);
        let wanted = title.to_owned();
        let revealed = tokio::task::spawn_blocking(move || logins.reveal(&wanted))
            .await
            .map_err(|error| self.login_store_failed(error))?;
        revealed.map_err(|refusal| match refusal {
            LoginRefusal::Unknown => EngineError::SavedLoginUnknown {
                title: title.to_owned(),
            },
            LoginRefusal::Ambiguous { count } => EngineError::SavedLoginAmbiguous {
                title: title.to_owned(),
                count,
            },
            LoginRefusal::Locked => EngineError::SavedLoginLocked,
            LoginRefusal::Store(detail) => self.login_store_failed(detail),
        })
    }

    /// 打つ。**打つ前に、出力へ「この字を伏せる」と覚えさせます。**
    async fn feed_login(
        &self,
        title: &str,
        resolved: &Resolved,
        secret: LoginSecret,
    ) -> Result<(), EngineError> {
        match resolved {
            Resolved::Console { id, submit, .. } => {
                let (console, stream) = self.ai_console(*id).await?;
                stream.mask(secret.expose());
                let mut keys = secret.expose().as_bytes().to_vec();
                if *submit {
                    keys.push(b'\r');
                }
                let typed = console.type_in(&keys).await;
                // 打ち終えた控えを、落とす前に消します。
                keys.fill(0);
                Ok(typed?)
            }
            Resolved::Operation { connection, .. } => {
                // 操作の出力は、接続ごとの出力へ流れます。
                self.stream_for(connection).await.mask(secret.expose());
                // **人が画面の欄に打って［許可］を押したのと同じ道を通す。**ただし、
                // この接続のあいだ覚える所には入れません（この 1 回の実行にだけ使って捨てます）。
                self.answer_operation_with_saved_login(title, &secret).await
            }
        }
    }

    /// AI が握っている、その番号の端末と、その出力。**握りが外れていたら断ります。**
    async fn ai_console(&self, id: u64) -> Result<(Arc<Console>, Arc<OutputStream>), EngineError> {
        let slot = self.console.lock().await;
        let Some(here) = slot.by_id(id) else {
            return Err(EngineError::ConsoleNotOpen);
        };
        if here.holder != Actor::Ai {
            return Err(super::held_by(here.holder));
        }
        match (here.console.clone(), here.stream.clone()) {
            (Some(console), Some(stream)) => Ok((console, stream)),
            _ => Err(EngineError::ConsoleNotOpen),
        }
    }

    /// 帯と診断に残す。**どの題を・どこへ・誰の許可で、だけ。**
    fn record_login_use(
        &self,
        title: String,
        resolved: &Resolved,
        approved_by: LoginApprovedBy,
    ) -> LoginUsed {
        let approved = match approved_by {
            LoginApprovedBy::Screen => "人が画面で許可しました",
            LoginApprovedBy::Away => "人が出先から 6 桁（パスワード用）で許可しました",
        };
        let line = format!(
            "use_saved_login 「{title}」 → {} — {approved}（打った中身は、どこにも残していません）",
            resolved.described()
        );
        self.diag.info(
            Stage::Exec,
            Some(resolved.connection()),
            format!("AI が {line}"),
        );
        // 受け取りは待ちません（出先の許可では、画面の前に誰も居ないのが前提です）。
        self.band.record(Actor::Ai, line);
        let (target, console, operation, submitted) = match resolved {
            Resolved::Console { id, submit, .. } => {
                (LoginTargetKind::Console, Some(*id), None, *submit)
            }
            Resolved::Operation { id, .. } => {
                (LoginTargetKind::Operation, None, Some(id.clone()), false)
            }
        };
        LoginUsed {
            title,
            target,
            connection: resolved.connection().to_owned(),
            console,
            operation,
            submitted,
            approved_by,
        }
    }
}

#[cfg(test)]
#[path = "saved_login_tests.rs"]
mod tests;
