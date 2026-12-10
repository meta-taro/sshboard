//! **出先の 6 桁を、エージェントへどう説明するか。**
//!
//! 6 桁は用途ごとに別です（走らせる許可・新しい操作の登録）。人の認証アプリでは
//! 別の項目で、人はどちらの数字を読むかを自分で選びます。**エージェントが用途を
//! 取り違えて頼むと、人は違う項目の数字を読み、通らないまま回数だけが減ります** ——
//! そして、片方の用途だと言ってもう片方の数字を引き出すことは、してはいけません。
//! ここは、その説明を 1 か所にまとめたものです。

/// 人の認証アプリでの項目名（画面が登録のときに付ける名前と同じ）。
pub(crate) const RUN_ENTRY: &str = "sshboard";
pub(crate) const REGISTER_ENTRY: &str = "sshboard-register";
/// 保存したパスワードを使うための項目。**`approve_with_code` では受けません**
/// （`use_saved_login` の `away_code` に渡します。何へ打つかと一緒に渡させるためです）。
pub(crate) const PASSWORD_ENTRY: &str = "sshboard-password";

/// `approve_with_code` に渡された 6 桁の用途。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodePurpose {
    Run,
    Register,
}

/// 引数から用途を決める。
///
/// `purpose` が無いときは、**指紋が付いていれば登録**（前の版の呼び方をそのまま受けるため）、
/// 無ければ実行です。
pub(crate) fn purpose_of(
    purpose: Option<&str>,
    has_fingerprint: bool,
) -> Result<CodePurpose, String> {
    let named = purpose.map(str::trim).filter(|named| !named.is_empty());
    match (named, has_fingerprint) {
        (None, true) | (Some("register"), _) => Ok(CodePurpose::Register),
        (None, false) | (Some("run"), false) => Ok(CodePurpose::Run),
        (Some("run"), true) => Err(
            "`purpose` が run なのに `fingerprint` が付いています。指紋は登録のときだけのものです。\
             どちらの用途の 6 桁を人にもらったのかを確かめてください"
                .to_owned(),
        ),
        // **パスワード用の 6 桁は、ここでは使わせない。**この口は「いま出ている問い」を通すもので、
        // 保存したパスワードを使う頼みは、題と打つ先を一緒に渡す `use_saved_login` が受けます。
        (Some("password"), _) => Err(format!(
            "パスワード用（`{PASSWORD_ENTRY}`）の 6 桁は、この口では受けません。\
             `use_saved_login` を、題と打つ先と一緒に、`away_code` にその 6 桁を入れて呼んでください。\
             6 桁は使っていません"
        )),
        (Some(other), _) => Err(format!(
            "`purpose` は run か register です（渡されたもの: {other}）"
        )),
    }
}

/// `propose_operation` の結果に足す、出先での登録の案内。
///
/// **エージェントの文章ではなく、ツールの結果そのもの**に載せます。RC の画面では、
/// 人がこれを開いて本物の全文を読めます。
///
/// - `draft`: 登録用の項目があるときの、登録される全文と指紋
/// - `run_paired`: 実行用の項目だけはあるか（あれば「出先からは登録できない」と言う）
pub(crate) fn away_note(draft: Option<(String, String)>, run_paired: bool) -> String {
    let Some((contents, fingerprint)) = draft else {
        if !run_paired {
            return String::new();
        }
        return format!(
            "\n\n**人が出先なら**: この提案は、出先からは登録できません。人の認証アプリに\
             登録用の項目（`{REGISTER_ENTRY}`）がまだ無いためです。人が机に戻って画面で登録します。\
             **実行用（`{RUN_ENTRY}`）の 6 桁を、登録のために頼まないでください** —— 通りません。\
             出先でも登録できるようにするには、人が机の前で、画面の［出先の許可］から\
             登録用の項目を足します。"
        );
    };
    format!(
        "\n\n**人が出先なら**: この結果を人に開いてもらい、下の全文を本人に読んでもらってください\
         （あなたの言葉で言い直さない）。登録してよければ、人は認証アプリの\
         **登録用の項目（`{REGISTER_ENTRY}`）**の 6 桁を返します。**実行用（`{RUN_ENTRY}`）とは別の項目・別の数字です** —— \
         頼むときは「新しい操作を登録するための、`{REGISTER_ENTRY}` の 6 桁」と正しく伝え、\
         実行の許可だと言って頼まないでください。\
         `approve_with_code` に `code` と `purpose: \"register\"` で渡すと登録されます（走りません）。\n\n\
         登録される全文:\n```toml\n{contents}```\n\
         指紋: `{fingerprint}`（読んだあとで中身が変わったことに気づくためのもの。\
         渡すなら `fingerprint` に。無くても登録できます）"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Option<(String, String)> {
        Some((
            "[[operation]]\nid = \"roster-cron\"\nrun = \"echo hi\"\nremote = true\n".to_owned(),
            "ABCD".to_owned(),
        ))
    }

    #[test]
    fn the_note_asks_for_the_register_entry_and_says_it_is_not_the_run_code() {
        let note = away_note(draft(), true);

        assert!(note.contains("登録用"), "{note}");
        assert!(note.contains(REGISTER_ENTRY), "項目の名前が無い: {note}");
        assert!(
            note.contains("別の項目"),
            "実行用とは別だと言っていない: {note}"
        );
        assert!(
            note.contains("purpose: \"register\""),
            "用途の渡し方が無い: {note}"
        );
        assert!(note.contains("echo hi"), "登録される全文が無い: {note}");
    }

    #[test]
    fn the_fingerprint_is_no_longer_presented_as_what_protects_registration() {
        let note = away_note(draft(), true);

        assert!(
            note.contains("無くても登録できます"),
            "指紋が要るかのように書いている: {note}"
        );
    }

    #[test]
    fn without_a_register_entry_the_note_says_away_registration_is_not_possible() {
        let note = away_note(None, true);

        assert!(note.contains("出先からは登録できません"), "{note}");
        assert!(
            note.contains("頼まないでください"),
            "実行用の 6 桁を頼むなと言っていない: {note}"
        );
        assert!(note.contains("画面"), "{note}");
    }

    #[test]
    fn nothing_is_added_when_the_person_never_set_up_away_approval() {
        assert_eq!(away_note(None, false), "");
    }

    #[test]
    fn the_purpose_defaults_to_running_and_a_fingerprint_alone_still_means_registering() {
        assert_eq!(purpose_of(None, false), Ok(CodePurpose::Run));
        assert_eq!(purpose_of(Some("run"), false), Ok(CodePurpose::Run));
        assert_eq!(
            purpose_of(Some("register"), false),
            Ok(CodePurpose::Register)
        );
        assert_eq!(
            purpose_of(Some("register"), true),
            Ok(CodePurpose::Register)
        );
        // 前の版の呼び方（指紋だけ）。
        assert_eq!(purpose_of(None, true), Ok(CodePurpose::Register));
    }

    #[test]
    fn a_password_code_is_sent_to_the_tool_that_knows_what_will_be_typed() {
        let refused = purpose_of(Some("password"), false).unwrap_err();

        assert!(refused.contains("use_saved_login"), "{refused}");
        assert!(refused.contains("away_code"), "{refused}");
        assert!(refused.contains(PASSWORD_ENTRY), "{refused}");
    }

    #[test]
    fn an_unknown_or_contradicting_purpose_is_refused_rather_than_guessed() {
        assert!(purpose_of(Some("both"), false).is_err());
        assert!(purpose_of(Some("run"), true).is_err());
    }
}
