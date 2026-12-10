//! **出先の許可（6 桁）**（2026-12-04・オーナーの決定）。
//!
//! 人が画面の前に居ないと、許可の問いは誰にも押されず、作業がそこで止まりました。
//! 出先の人は Claude Code のリモート（RC）でエージェントと話しています。
//! **RC の会話はエージェントが全部読めて、自分で打ち返せる**ので、
//! 「許可」や合言葉を会話に出しても、押したのが人だとは言えません。
//!
//! そこで**スマホの認証アプリの 6 桁**を使います。種は机の前で一度だけ登録し、
//! エージェントは持ちません。**打ち返された 6 桁が合うことが、人が答えた証明**です。
//!
//! 「押した時点で人が居た」を**溜まらないこと**で作る立場は変えません ——
//! 6 桁は 30 秒で変わり、1 度使えば通らず、**問いが出ていないときは何も許可しません。**
//!
//! **出先から許可できるのは、人が `operations.toml` に `remote = true` と書いた操作だけ**です。
//! パスワードの要る操作は、打つ場所が画面にしか無いので、出先からは許可しません。
//!
//! # 6 桁は、用途ごとに別の種
//!
//! 6 桁が言えるのは「認証アプリを持っている人が、いま答えた」までで、
//! **何に答えたのかは言えません。**種が 1 つだった間は、「X を走らせるので 6 桁をください」と
//! 頼んで受け取った数字を、**別の操作の登録**に使えました。登録のときに添えていた指紋は
//! ツールの結果に出るもので、エージェントにも読めるので、守りになっていませんでした。
//!
//! 6 桁を中身に結び付けることはできないので、**用途に結び付けます**（[`RemotePurpose`]）。
//! 人は認証アプリに「実行」と「登録」を別々の項目として持ち、どちらの数字を読むかを自分で選びます。
//! 種・使い回しの禁止・違った回数は、用途ごとに別です。

use sshboard_band::Actor;
use sshboard_credentials::{OneTimeKey, Verdict};
use sshboard_diag::Stage;
use tokio::time::Instant;

use super::{operation_block, Approval, Engine};
use crate::error::EngineError;

/// **続けて違ってよい回数。**ここで止め、画面の前で登録し直すまで使えません。
///
/// 6 桁は 100 万通りで、1 回に当たる見込みは前後のずれを入れても 3/1,000,000。
/// 5 回で止めれば、総当たりで通る見込みは無視できる大きさに収まります。
const WRONG_LIMIT: u32 = 5;

/// **出先の 6 桁の用途。**用途ごとに別の種を持ち、片方の数字はもう片方を通しません。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePurpose {
    /// 人が `remote = true` と書いた、登録済みの操作を走らせる許可。
    Run,
    /// AI が出した新しい操作の案を、`operations.toml` へ登録する。
    Register,
    /// **保存したパスワードを、AI が握っている端末へ打つ**（AI は中身を読みません）。
    ///
    /// 実行の数字で打てると、「X を走らせるので 6 桁をください」と頼んで受け取った数字で、
    /// 人の知らないうちにパスワードを使えてしまいます。
    Password,
}

/// 1 つの用途の状態。**種は外へ出しません。**
#[derive(Default)]
pub(super) struct PurposeGate {
    key: Option<OneTimeKey>,
    /// 前に通した区切り。**これ以前の数字は通しません**（使い回させない）。
    last_step: Option<u64>,
    /// 続けて違った回数。通れば 0 に戻ります。
    wrong: u32,
}

/// 出先の許可の状態。**用途ごとに別々**で、互いの記録に触りません。
#[derive(Default)]
pub(crate) struct RemoteGate {
    run: PurposeGate,
    register: PurposeGate,
    password: PurposeGate,
}

impl RemotePurpose {
    /// 人の認証アプリでの、項目の呼び名。
    fn entry(self) -> &'static str {
        match self {
            RemotePurpose::Run => "実行用",
            RemotePurpose::Register => "登録用",
            RemotePurpose::Password => "パスワード用",
        }
    }
}

impl RemoteGate {
    pub(super) fn of(&mut self, purpose: RemotePurpose) -> &mut PurposeGate {
        match purpose {
            RemotePurpose::Run => &mut self.run,
            RemotePurpose::Register => &mut self.register,
            RemotePurpose::Password => &mut self.password,
        }
    }
}

impl Engine {
    /// ある用途の種を置く（`None` で外す）。**画面（人）だけが呼びます。**
    ///
    /// 置き直すと、**その用途の**使った数字の記録と、違った回数も戻ります
    /// （止まっていたら解けます）。もう片方の用途には触りません。
    pub async fn set_remote_key_for(&self, purpose: RemotePurpose, key: Option<OneTimeKey>) {
        *self.remote.lock().await.of(purpose) = PurposeGate {
            key,
            ..PurposeGate::default()
        };
    }

    /// ある用途の種が登録されているか。**種そのものは返しません。**
    pub async fn remote_key_registered_for(&self, purpose: RemotePurpose) -> bool {
        self.remote.lock().await.of(purpose).key.is_some()
    }

    /// **実行の許可**の種を置く（`None` で外す）。[`Self::set_remote_key_for`] の実行の側。
    pub async fn set_remote_key(&self, key: Option<OneTimeKey>) {
        self.set_remote_key_for(RemotePurpose::Run, key).await;
    }

    /// **実行の許可**が登録されているか。
    pub async fn remote_key_registered(&self) -> bool {
        self.remote_key_registered_for(RemotePurpose::Run).await
    }

    /// **人が打ち返した「実行」の 6 桁で、いま画面に出ている問いを許可する。**
    ///
    /// 見るのは実行の種だけです。**登録の 6 桁では通りません。**
    ///
    /// 通ったら、許可した操作の id を返します。待っていた `run_operation` は、
    /// そのまま進みます（呼び直す必要はありません）。
    ///
    /// # Errors
    ///
    /// 通さなかったときは [`EngineError::RemoteApprovalRefused`]。**画面の問いは残します。**
    pub async fn approve_with_code(
        &self,
        typed: &str,
        unix_secs: u64,
    ) -> Result<String, EngineError> {
        let mut remote = self.remote.lock().await;
        let gate = remote.of(RemotePurpose::Run);
        // 登録されていて、止まっていないこと（問いの中身を見る前に断る）。
        usable_key(gate, RemotePurpose::Run)?;
        let Some(asked) = self.operation_request.borrow().clone() else {
            // **先回りの許可を溜めない。**
            return Err(refused("いま許可を待っている操作がありません"));
        };
        let remote_ok = self
            .operations()?
            .get(&asked.id)
            .is_some_and(|operation| operation.remote);
        if !remote_ok {
            return Err(refused(&format!(
                "{} は出先から許可できません（operations.toml のその操作に remote = true が書かれていません。書けるのは人だけです）",
                asked.id
            )));
        }
        if asked.needs_secret {
            return Err(refused(
                "この操作はパスワードが要ります。パスワードを打つ場所は画面にしか無いので、出先からは許可できません",
            ));
        }

        self.spend_code(
            gate,
            RemotePurpose::Run,
            typed,
            unix_secs,
            &asked.id,
            Some(&asked.connection),
        )?;
        drop(remote);

        // **ここからは画面で［許可］を押したのと同じ**（札を 1 枚置き、問いを下ろす）。
        self.operation_request.send_replace(None);
        self.remember_answer(&asked.id, &asked.connection, true)
            .await;
        self.operation_approvals.lock().await.push(Approval {
            id: asked.id.clone(),
            connection: asked.connection.clone(),
            runs: asked.runs,
            at: Instant::now(),
            secret: None,
        });
        self.diag.info(
            Stage::Exec,
            Some(&asked.connection),
            format!("人が出先から 6 桁で {} を許可しました", asked.id),
        );
        // **人は出先に居ました。**机に戻ったとき、何が許可されたかを帯で読めるように残します。
        // 受け取りは待ちません（画面の前に誰も居ないのが、この口の前提です）。
        self.band.record(
            Actor::Human,
            format!(
                "approve_with_code `{}` — 出先から 6 桁（実行用）で許可しました: {}",
                asked.id, asked.connection
            ),
        );
        Ok(asked.id)
    }

    /// **いま出ている提案の、出先で人が読む全文と指紋。**
    ///
    /// 全文は、登録したときに `operations.toml` へ書く文字列そのもの（`remote = true` 付き）。
    /// **登録用の種が無ければ `None`** —— 出先からは登録できないので、できるかのように見せません。
    ///
    /// 指紋は、読んだあとで中身が変わったことに**気づくため**のものです。
    /// ツールの結果に出てエージェントにも読めるので、**守りには数えません。**
    /// 守っているのは、登録用の 6 桁が実行用と別であることです。
    pub async fn proposal_for_remote(&self) -> Option<(String, String)> {
        let proposal = self.operation_proposal()?;
        let mut remote = self.remote.lock().await;
        let key = remote.of(RemotePurpose::Register).key.as_ref()?;
        let contents = operation_block(&proposal, true);
        let fingerprint = key.fingerprint(&contents);
        Some((contents, fingerprint))
    }

    /// いま出ている提案の指紋だけ。
    pub async fn proposal_fingerprint(&self) -> Option<String> {
        self.proposal_for_remote()
            .await
            .map(|(_, fingerprint)| fingerprint)
    }

    /// **出先の人が、提案の全文を読んで「登録」の 6 桁を打ち返した。**登録します（走らせません）。
    ///
    /// 見るのは登録の種だけです。**実行の 6 桁では通りません** ——
    /// 「走らせるので 6 桁をください」と頼んで受け取った数字で、別の操作を足させないためです。
    /// 登録の種が無ければ、出先からは登録できません（画面で登録します）。
    ///
    /// 指紋は渡されたときだけ見ます（読み違い・差し替えに気づくため。守りには数えません）。
    ///
    /// 登録した操作には `remote = true` が付きます（出先で足したものを、出先で走らせるため）。
    /// **走らせるには、いつもどおり実行の許可が要ります**（こんどは実行の 6 桁で）。
    ///
    /// # Errors
    ///
    /// 通さなかったときは [`EngineError::RemoteApprovalRefused`]。**提案は画面に残します。**
    pub async fn register_with_code(
        &self,
        typed: &str,
        typed_fingerprint: Option<&str>,
        unix_secs: u64,
    ) -> Result<String, EngineError> {
        let mut remote = self.remote.lock().await;
        let gate = remote.of(RemotePurpose::Register);
        let key = usable_key(gate, RemotePurpose::Register)?;
        let Some(proposal) = self.operation_proposal() else {
            return Err(refused("いま登録を待っている提案がありません"));
        };
        let contents = operation_block(&proposal, true);
        // **指紋を 6 桁より先に見る。**読み違いで 6 桁を無駄にさせない。
        if typed_fingerprint.is_some_and(|typed| !key.fingerprint_matches(&contents, typed)) {
            return Err(refused(&format!(
                "指紋が合いません。{} の中身が、人が読んだものと違うか、打ち間違いです。\
                 pending_status の結果の全文と指紋を、人にもう一度読んでもらってください",
                proposal.id
            )));
        }
        self.spend_code(
            gate,
            RemotePurpose::Register,
            typed,
            unix_secs,
            &proposal.id,
            None,
        )?;
        drop(remote);

        self.write_operation(&proposal, true)?;
        self.diag.info(
            Stage::Exec,
            None,
            format!(
                "人が出先から 6 桁（登録用）で {} を登録しました（remote = true・まだ走っていません）",
                proposal.id
            ),
        );
        // **人は出先に居ました。**机に戻ったとき、何が足されたかを帯で読めるように、
        // 走る文字列ごと残します。受け取りは待ちません（画面の前に誰も居ないのが前提です）。
        self.band.record(
            Actor::Human,
            format!(
                "approve_with_code `{}` — 出先から 6 桁（登録用）で登録しました（remote = true・まだ走っていません）: {}",
                proposal.id, proposal.run
            ),
        );
        Ok(proposal.id)
    }

    /// **6 桁を 1 回使う。**使い回しの禁止と違った回数は、渡された用途のものだけを動かします。
    pub(super) fn spend_code(
        &self,
        gate: &mut PurposeGate,
        purpose: RemotePurpose,
        typed: &str,
        unix_secs: u64,
        what: &str,
        connection: Option<&str>,
    ) -> Result<(), EngineError> {
        // **見るのは、渡された用途の種だけ。**もう片方の種には当てません。
        let key = usable_key(gate, purpose)?;
        match key.check(typed, unix_secs, gate.last_step) {
            Verdict::Accepted { step } => {
                gate.last_step = Some(step);
                gate.wrong = 0;
                Ok(())
            }
            Verdict::AlreadyUsed => Err(refused(
                "その 6 桁はもう使われました。認証アプリの数字が変わるのを待って、新しい 6 桁をもらってください",
            )),
            Verdict::Wrong => {
                gate.wrong += 1;
                let left = WRONG_LIMIT - gate.wrong;
                self.diag.warn(
                    Stage::Exec,
                    connection,
                    format!(
                        "出先の 6 桁（{}）が合いませんでした（{what}・あと {left} 回）",
                        purpose.entry()
                    ),
                );
                Err(refused(&format!(
                    "6 桁が合いません（あと {left} 回で止まります）。ここで要るのは{}の 6 桁です。\
                     実行用・登録用・パスワード用は、人の認証アプリでは別の項目です —— \
                     どの用途の数字が要るのかを人に正しく伝え、その項目の数字をもらってください",
                    purpose.entry()
                )))
            }
        }
    }
}

/// その用途で、登録されていて、止まっていない種。
pub(super) fn usable_key(
    gate: &PurposeGate,
    purpose: RemotePurpose,
) -> Result<OneTimeKey, EngineError> {
    let Some(key) = gate.key.clone() else {
        return Err(refused(match purpose {
            RemotePurpose::Run => {
                "出先の許可が登録されていません。机の前で、画面の［出先の許可］からスマホを登録してください"
            }
            RemotePurpose::Register => {
                "出先からは登録できません。登録用の 6 桁が、まだ用意されていません。\
                 この提案は、人が画面の前で登録します（提案は画面に出たままです）。\
                 出先でも登録できるようにするには、人が机の前で、画面の［出先の許可］から\
                 登録用の項目を認証アプリへ足します。**実行用の 6 桁では登録できません**"
            }
            RemotePurpose::Password => {
                "出先からは、保存したパスワードを使えません。パスワード用の 6 桁が、まだ用意されていません。\
                 出先でも使えるようにするには、人が机の前で、画面の［出先の許可］から\
                 パスワード用の項目（sshboard-password）を認証アプリへ足します。\
                 **実行用・登録用の 6 桁では使えません**"
            }
        }));
    };
    if gate.wrong >= WRONG_LIMIT {
        return Err(refused(match purpose {
            RemotePurpose::Run => {
                "6 桁が続けて違ったので、出先の許可を止めています。画面の前で登録し直すまで使えません"
            }
            RemotePurpose::Register => {
                "6 桁が続けて違ったので、出先からの登録を止めています。画面の前で登録用の項目を登録し直すまで使えません"
            }
            RemotePurpose::Password => {
                "6 桁が続けて違ったので、出先から保存したパスワードを使う口を止めています。\
                 画面の前でパスワード用の項目を登録し直すまで使えません"
            }
        }));
    }
    Ok(key)
}

fn refused(reason: &str) -> EngineError {
    EngineError::RemoteApprovalRefused {
        reason: reason.to_owned(),
    }
}
