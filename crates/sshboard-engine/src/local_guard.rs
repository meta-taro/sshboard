//! **AI に、手元の秘密を持ち出させない。**
//!
//! `upload_file` は手元のパスを 1 つ受け取り、その中身をサーバーへ上げます。
//! AI が名指しするパスを何でも読むと、**sshboard 自身の接続一覧・MCP の合言葉・
//! `~/.ssh` の秘密鍵**をサーバーへ上げて、`read_file` で読み戻せます。
//! AI へは接続先も認証情報も渡さない、という約束の抜け道になります。
//!
//! 断るのは **AI だけ**です（人は普通の SFTP クライアントとして、何でも上げられます）。
//!
//! 見るのは 2 つ:
//!
//! 1. **場所** —— `~/.ssh` と、sshboard の設定の置き場（接続一覧の在る所）の下。
//!    **リンクを解いた先で見ます**（綴りを変えただけで通さない）。
//! 2. **中身** —— 秘密鍵に読めるもの。鍵は `~/.ssh` の外にも置かれます。

use std::path::{Path, PathBuf};

/// PEM の秘密鍵の見出しに必ず入る並び（`-----BEGIN … PRIVATE KEY-----`）。
const PEM_PRIVATE_KEY_MARK: &[u8] = b"PRIVATE KEY-----";
/// OpenSSH の秘密鍵を base64 から戻した先頭。
const OPENSSH_KEY_MAGIC: &[u8] = b"openssh-key-v1";

/// AI に読ませないディレクトリ。**在るものだけ、リンクを解いた形で返します。**
pub(crate) fn guarded_dirs(connections_path: &Path) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let candidates = [
        home.map(|home| PathBuf::from(home).join(".ssh")),
        connections_path.parent().map(Path::to_path_buf),
        // 接続一覧を別の場所から読んでいても、既定の置き場には合言葉が在りうる。
        sshboard_connections::default_path()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf)),
    ];
    candidates
        .into_iter()
        .flatten()
        .filter(|dir| !dir.as_os_str().is_empty())
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .collect()
}

/// その手元のパスを、AI が上げてよいか。**駄目なら、人と AI が読む理由を返します。**
pub(crate) fn refuse_guarded_path(local: &Path, guarded: &[PathBuf]) -> Result<(), String> {
    // **解けないものは通さない**（無い・読めない。どのみち上げられない）。
    let real =
        std::fs::canonicalize(local).map_err(|error| format!("{}: {error}", local.display()))?;
    if guarded.iter().any(|dir| real.starts_with(dir)) {
        return Err(format!(
            "{} は AI からは上げられません（SSH の鍵か、sshboard の設定の置き場です）。\
             要るなら、人が sshboard の画面から上げてください",
            local.display()
        ));
    }
    Ok(())
}

/// 中身が秘密鍵に読めるなら断る。
pub(crate) fn refuse_private_key(local: &Path, bytes: &[u8]) -> Result<(), String> {
    if looks_like_private_key(bytes) {
        return Err(format!(
            "{} は秘密鍵に見えます。AI からは上げられません。\
             要るなら、人が sshboard の画面から上げてください",
            local.display()
        ));
    }
    Ok(())
}

fn looks_like_private_key(bytes: &[u8]) -> bool {
    bytes.starts_with(OPENSSH_KEY_MAGIC)
        || bytes
            .windows(PEM_PRIVATE_KEY_MARK.len())
            .any(|window| window == PEM_PRIVATE_KEY_MARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pem_private_key_header_is_recognised() {
        for header in [
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "-----BEGIN RSA PRIVATE KEY-----",
            "-----BEGIN EC PRIVATE KEY-----",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN ENCRYPTED PRIVATE KEY-----",
        ] {
            let text = format!("some preamble\n{header}\nnot-a-real-key\n");
            assert!(looks_like_private_key(text.as_bytes()), "{header}");
        }
        assert!(looks_like_private_key(b"openssh-key-v1\0rest"));
    }

    #[test]
    fn a_public_key_and_ordinary_text_are_not_mistaken_for_one() {
        assert!(!looks_like_private_key(
            b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA not-a-real-key"
        ));
        assert!(!looks_like_private_key(b"-----BEGIN CERTIFICATE-----\n"));
        assert!(!looks_like_private_key(b"notes about openssh-key-v1"));
        assert!(!looks_like_private_key(b""));
    }

    #[test]
    fn a_file_under_a_guarded_directory_is_refused_and_a_sibling_is_not() {
        // `~/.ssh` の代わり。**本物の手元には触らない。**
        let home = tempfile::tempdir().expect("一時ディレクトリ");
        let ssh = home.path().join(".ssh");
        std::fs::create_dir(&ssh).expect("作れない");
        let inside = ssh.join("config");
        let beside = home.path().join(".ssh-notes.txt");
        std::fs::write(&inside, "Host x\n").expect("置けない");
        std::fs::write(&beside, "notes\n").expect("置けない");
        let guarded = vec![std::fs::canonicalize(&ssh).expect("解けない")];

        assert!(refuse_guarded_path(&inside, &guarded).is_err());
        // **名前が前方一致するだけの隣**は通す（`.ssh` と `.ssh-notes.txt`）。
        assert_eq!(refuse_guarded_path(&beside, &guarded), Ok(()));
    }

    #[test]
    fn a_path_that_cannot_be_resolved_is_refused_rather_than_let_through() {
        let dir = tempfile::tempdir().expect("一時ディレクトリ");
        assert!(refuse_guarded_path(&dir.path().join("nothing-here"), &[]).is_err());
    }
}
