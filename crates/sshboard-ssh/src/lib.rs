//! SSH 1 本の上で `sftp` と `exec` を扱う層。
//!
//! **SFTP の実装を 2 つ持ちません。裏で見えないセッションを張りません**（PRD §4-1）。
//! **ホスト鍵を必ず検証します**（D6）。

mod fenced_write;
mod hostkey;
mod human_transfer;
mod key_file;
mod link_landing;
mod pkcs8_cipher;
mod session;
mod shell;
mod write_scope;

pub use hostkey::{decide, fingerprint, fingerprints_for, SeenHostKey, Trust};
pub use human_transfer::{CancelFlag, MoveError, Moved, TransferWatch};
pub use key_file::{inspect_key, KeyFacts, KeyFormat, KeyVerdict};
pub use link_landing::{Landing, LinkLanding};
pub use session::{Auth, Console, DirEntry, FileFacts, Ran, SshError, SshSession, Target};
#[doc(hidden)]
pub use session::{WriteStep, WriteStepHook};
/// 遠くのシェルへ渡す引数を囲う。**引数を素で埋め込む経路を作らない。**
pub use shell::quote;
pub use write_scope::{Refusal, WriteScope};
