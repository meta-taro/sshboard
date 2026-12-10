//! **保存したパスワードを、AI が読まずに使う口。**
//!
//! 人のパスワード管理（画面の「パスワード」）に入っている 1 件を、AI が握っている端末や、
//! パスワード待ちの操作の問いへ、**実行体が直接打ちます。**AI に返るのは
//! 「打った／打たなかった」だけです。
//!
//! - `list_saved_logins` は**題だけ**（ユーザー名・URL・メモ・パスワード・長さは出ません）
//! - `use_saved_login` は**使うたびに人が画面で確かめます**。「今後も許可」はありません
//! - 出先からは、パスワード用の 6 桁（`sshboard-password`）を添えて
//!
//! **パスワードを返す口・写す口は、ここにも、ほかのどこにも置きません。**

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router, ErrorData};
use serde::Deserialize;
use sshboard_band::Actor;
use sshboard_engine::{LoginApproval, LoginTarget, LoginTargetKind};
use tokio_util::sync::CancellationToken;

use crate::server::SshboardMcp;
use crate::ssh_tools::{refuse, until_cancelled};

/// 人の答えを待つ長さの既定（席の呼びの上限より短く）。
const DEFAULT_WAIT_SECS: u32 = 50;
/// 待てる上限。
const MAX_WAIT_SECS: u32 = 300;

/// `use_saved_login` の引数。**パスワードを渡す欄はありません。**
#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct UseSavedLogin {
    /// 使う項目の題。`list_saved_logins` が返したものを、そのまま。
    pub title: String,
    /// どこへ打つか。`console`（省略時）は、あなたが握っている端末。
    /// `operation` は、いま画面に出ている、パスワード待ちの `run_operation` の問い。
    pub target: Option<String>,
    /// 端末の番号（`list_consoles` に出ます）。`target` が console のとき、これが最優先。
    pub console_id: Option<u64>,
    /// どの接続の端末か。省略すると、人の画面が向いている接続。
    /// **あなたが握っていない端末へは打てません。**
    pub connection_id: Option<String>,
    /// 打ったあとに Enter も打つか。**省略すると打ちません**（あなたが確かめてから押せます）。
    pub submit: Option<bool>,
    /// **人が出先のときだけ。**人が認証アプリの `sshboard-password` の項目から読んで
    /// 打ち返した 6 桁を、そのまま。渡すと、画面の問いは出さずに、この 6 桁で通します。
    /// 実行用（`sshboard`）・登録用（`sshboard-register`）の数字では通りません。
    pub away_code: Option<String>,
    /// **人が出先のときだけ。**`away_code` と一緒に、人が打ち返した 4 文字の指紋を、そのまま。
    /// 指紋は、この道具を `away: true` だけで呼んだ結果（人が読む文）に付いています。
    pub away_fingerprint: Option<String>,
    /// **人が出先のとき、最初の呼びで true。**何も打たず、人に読んでもらう文と指紋を返します。
    pub away: Option<bool>,
    /// 画面の人の答えを何秒まで待つか。**省略したら 50**。1〜300 へ丸めます。
    pub timeout_secs: Option<u32>,
}

/// 引数から、打つ先を決める。
fn target_of(request: &UseSavedLogin) -> Result<LoginTarget, String> {
    let named = request
        .target
        .as_deref()
        .map(str::trim)
        .filter(|named| !named.is_empty());
    match named {
        None | Some("console") => Ok(LoginTarget::Console {
            id: request.console_id,
            on: request.connection_id.clone(),
            submit: request.submit.unwrap_or(false),
        }),
        Some("operation") => {
            if request.console_id.is_some() || request.submit.is_some() {
                return Err(
                    "`target` が operation のとき、`console_id` と `submit` は渡せません \
                     （打つ先は、画面に出ているパスワード待ちの操作の問いです）"
                        .to_owned(),
                );
            }
            Ok(LoginTarget::Operation)
        }
        Some(other) => Err(format!(
            "`target` は console か operation です（渡されたもの: {other}）"
        )),
    }
}

/// 出先の頼みの段。
#[derive(Debug, PartialEq, Eq)]
enum Away {
    /// 画面の人に聞く（出先ではない）。
    No,
    /// 人に読んでもらう文と指紋を返す段。**6 桁には触りません。**
    Preview,
    /// 人が打ち返した 6 桁と指紋で通す段。
    Approve { code: String, fingerprint: String },
}

fn filled(given: Option<&str>) -> Option<String> {
    given
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// 引数から、出先の頼みのどの段かを決める。
///
/// **6 桁と指紋が両方そろったときだけ、通す段**です。片方でも欠けていれば、読む文を返す段に戻します
/// （6 桁だけで通す道を残さない。欠けているときに 6 桁を使うこともありません）。
fn away_of(request: &UseSavedLogin) -> Away {
    let code = filled(request.away_code.as_deref());
    let fingerprint = filled(request.away_fingerprint.as_deref());
    match (code, fingerprint) {
        (Some(code), Some(fingerprint)) => Away::Approve { code, fingerprint },
        (None, None) if request.away != Some(true) => Away::No,
        _ => Away::Preview,
    }
}

fn to_json(value: &serde_json::Value) -> Result<String, ErrorData> {
    serde_json::to_string(value).map_err(|error| ErrorData::internal_error(error.to_string(), None))
}

#[tool_router(router = login_tool_router, vis = "pub")]
impl SshboardMcp {
    /// 保存した項目の**題だけ**。
    #[tool(
        description = "List the TITLES of the logins the person saved in sshboard's password \
                       manager. Titles only: no user name, URL, note, password, or password \
                       length - and there is no tool that returns those. Works while the \
                       password manager is locked. Use a title with use_saved_login to have a \
                       password typed for you without ever seeing it. Touches no remote server."
    )]
    pub async fn list_saved_logins(&self) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let titles = engine.saved_login_titles().await.map_err(refuse)?;
        // **人のパスワード管理を覗いたことは、帯に残します**（読んだのは題だけ）。
        // 受け取りは待ちません（サーバーへ触らないので、画面が固まっていても害がありません）。
        self.band().record(
            Actor::Ai,
            format!(
                "list_saved_logins — 保存した項目の題だけを読みました（{} 件）",
                titles.len()
            ),
        );
        to_json(&serde_json::json!({
            "titles": titles,
            "only": "titles. User names, URLs, notes and passwords are never returned.",
        }))
    }

    /// 保存したパスワードを、AI が握っている先へ打つ。**中身は返しません。**
    #[tool(
        description = "Have sshboard type the password of one saved login for you - into the \
                       console you are holding, or into a run_operation question that is \
                       waiting for a password. **You never see the password**: the result says \
                       only that it was typed (or why not) - never the value, its length, or \
                       anything derived from it. Do not try to learn it: do not make the remote \
                       side print, transform, store, or send what was typed. \
                       \
                       **The person confirms every single use on their screen.** A dialog shows \
                       the title, the connection and console (or the operation), and the last \
                       line of that console, and this call **waits right there** (timeout_secs, \
                       default 50, max 300) until they press a button. There is no standing \
                       approval. If the password manager is locked, they unlock it in that same \
                       dialog. If they decline, do not ask again unless they tell you to. If \
                       nobody answers in time, the question is taken down and nothing is typed - \
                       call again when the person is at the screen. \
                       \
                       `target: \"console\"` (default): the console must be one YOU hold \
                       (console_open), named by console_id or connection_id. Call this only \
                       when that console is actually showing a password prompt - the person \
                       sees its last line and will decline otherwise. `submit: true` also \
                       presses Enter; without it the password sits at the prompt and you send \
                       the newline yourself with console_type. If the remote echoes what was \
                       typed, the echo shows as ******** in read_console and on screen. \
                       \
                       `target: \"operation\"`: answers the password box of the run_operation \
                       question that is on screen right now (pending_status shows \
                       waitingForOperation with needsSecret true). Confirming it also approves \
                       that run, exactly as if the person had typed the password and pressed \
                       Allow - then call run_operation once more. \
                       \
                       **When the person is away from the screen** it takes two calls. \
                       First call this with `away: true` (no code): nothing is typed, and the \
                       result carries `readThis` - the exact sentence saying which saved login \
                       goes where and whether Enter is pressed - and a 4-letter `fingerprint`. \
                       Tell the person to open that tool result and read the sentence \
                       themselves; do not retell it. They answer with the fingerprint and the \
                       6 digits of the `sshboard-password` entry in their authenticator app - \
                       a THIRD entry, different from `sshboard` (run) and `sshboard-register` \
                       (register); those codes do not work here and this one does not work \
                       there. Then call again with the same title and target plus `away_code` \
                       and `away_fingerprint`, exactly as they typed them. If you changed \
                       anything after they read it (title, console, submit), the fingerprint \
                       no longer matches and it is refused without spending the code. No \
                       dialog is shown on this path. It works only for a console (never an \
                       operation that needs a password), only when the last line of that \
                       console is a password prompt (a line naming a password and ending in a \
                       colon - the person cannot see the console, so sshboard checks), and \
                       only while the password manager is still unlocked on the desk machine - \
                       the code approves a use, it does not unlock anything. Five wrong codes \
                       in a row stop this purpose until they set it up again at the screen. \
                       \
                       **Do not put a declined request up again.** The same title and target \
                       are refused for two minutes after the person declines, and three \
                       declines in a row pause this tool for ten minutes or until the person \
                       does something at the screen. Say in words what you need instead. \
                       \
                       Every use is written to the activity band - which title, where, and \
                       whether it was approved at the screen or from away. Never the value."
    )]
    pub async fn use_saved_login(
        &self,
        Parameters(request): Parameters<UseSavedLogin>,
        ct: CancellationToken,
    ) -> Result<String, ErrorData> {
        let engine = self.engine()?;
        let target = target_of(&request).map_err(|why| ErrorData::invalid_params(why, None))?;
        let approval = match away_of(&request) {
            Away::Preview => {
                // **何も打たない。**出先の人に読んでもらう文と指紋を返すだけです。
                let preview = engine
                    .away_login_preview(&request.title, target)
                    .await
                    .map_err(refuse)?;
                return to_json(&serde_json::json!({
                    "typed": false,
                    "readThis": preview.contents,
                    "fingerprint": preview.fingerprint,
                    "codeFromEntry": crate::away::PASSWORD_ENTRY,
                    "next": "Nothing was typed. Have the person open this result and read \
                             `readThis` themselves, then answer with the fingerprint and the 6 \
                             digits of their sshboard-password entry. Call again with the same \
                             title and target plus away_code and away_fingerprint.",
                }));
            }
            Away::Approve { code, fingerprint } => LoginApproval::Away {
                code,
                fingerprint,
                // **時刻はこの機械の時計。**AI に時刻を渡させない（ずらして古い数字を通させない）。
                unix_secs: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|error| ErrorData::internal_error(error.to_string(), None))?
                    .as_secs(),
            },
            Away::No => {
                let secs = request
                    .timeout_secs
                    .unwrap_or(DEFAULT_WAIT_SECS)
                    .clamp(1, MAX_WAIT_SECS);
                LoginApproval::Screen {
                    how_long: std::time::Duration::from_secs(u64::from(secs)),
                }
            }
        };
        // **呼んだ側が取り消したら、待つのをやめる。**待つのをやめると、問いも画面から下ります。
        let used = until_cancelled(&ct, async {
            engine
                .use_saved_login(&request.title, target, approval)
                .await
                .map_err(refuse)
        })
        .await?;
        let next = match used.target {
            LoginTargetKind::Console if used.submitted => {
                "Typed, then Enter. Read what came back with read_console."
            }
            LoginTargetKind::Console => {
                "Typed, without Enter. Send the newline yourself with console_type when ready."
            }
            LoginTargetKind::Operation => {
                "The password was given and that run is approved. Call run_operation once more."
            }
        };
        let mut answer = serde_json::to_value(&used)
            .map_err(|error| ErrorData::internal_error(error.to_string(), None))?;
        if let Some(fields) = answer.as_object_mut() {
            fields.insert("typed".to_owned(), serde_json::Value::Bool(true));
            fields.insert(
                "next".to_owned(),
                serde_json::Value::String(next.to_owned()),
            );
        }
        to_json(&answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(target: Option<&str>) -> UseSavedLogin {
        UseSavedLogin {
            title: "wiki".to_owned(),
            target: target.map(str::to_owned),
            console_id: None,
            connection_id: None,
            submit: None,
            away_code: None,
            away_fingerprint: None,
            away: None,
            timeout_secs: None,
        }
    }

    #[test]
    fn from_away_a_code_alone_never_approves_it_only_gets_the_text_to_read() {
        let only_code = UseSavedLogin {
            away_code: Some("123456".to_owned()),
            ..request(None)
        };
        let only_fingerprint = UseSavedLogin {
            away_fingerprint: Some("ABCD".to_owned()),
            ..request(None)
        };
        let asked_to_preview = UseSavedLogin {
            away: Some(true),
            ..request(None)
        };
        let both = UseSavedLogin {
            away_code: Some(" 123456 ".to_owned()),
            away_fingerprint: Some("abcd".to_owned()),
            ..request(None)
        };

        assert_eq!(away_of(&request(None)), Away::No);
        assert_eq!(away_of(&only_code), Away::Preview, "6 桁だけで通る");
        assert_eq!(away_of(&only_fingerprint), Away::Preview);
        assert_eq!(away_of(&asked_to_preview), Away::Preview);
        assert_eq!(
            away_of(&both),
            Away::Approve {
                code: "123456".to_owned(),
                fingerprint: "abcd".to_owned()
            }
        );
    }

    #[test]
    fn the_console_is_the_default_target_and_enter_is_not_pressed_unless_asked() {
        let target = target_of(&request(None)).expect("打つ先が決まらない");

        assert_eq!(
            target,
            LoginTarget::Console {
                id: None,
                on: None,
                submit: false
            }
        );
    }

    #[test]
    fn a_console_number_and_enter_are_carried_through() {
        let asked = UseSavedLogin {
            console_id: Some(3),
            submit: Some(true),
            ..request(Some("console"))
        };

        assert_eq!(
            target_of(&asked),
            Ok(LoginTarget::Console {
                id: Some(3),
                on: None,
                submit: true
            })
        );
    }

    #[test]
    fn the_operation_target_takes_no_console_arguments() {
        assert_eq!(
            target_of(&request(Some("operation"))),
            Ok(LoginTarget::Operation)
        );
        let mixed = UseSavedLogin {
            console_id: Some(3),
            ..request(Some("operation"))
        };
        assert!(target_of(&mixed).is_err(), "端末の番号を黙って捨てた");
    }

    #[test]
    fn an_unknown_target_is_refused_rather_than_guessed() {
        assert!(target_of(&request(Some("browser"))).is_err());
    }

    #[test]
    fn there_is_no_argument_that_carries_a_password_in() {
        let schema = serde_json::to_string(&rmcp::schemars::schema_for!(UseSavedLogin))
            .expect("引数の形を書けない");

        assert!(
            !schema.contains("\"password\""),
            "パスワードを渡す欄がある: {schema}"
        );
    }
}
