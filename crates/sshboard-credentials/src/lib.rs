//! 資格情報を **OS 資格情報ストアと ssh-agent へ委譲する**（D11）。
//!
//! **自前の鍵ストアを作りません。**作った瞬間に漏洩の責任を製品が引き受けます。
//! 持たなければ守らなくてよい。
//!
//! [`vault`] は、人のふだんの ID とパスワードの入れ物です（SSH とは関係ありません）。
//! **これも置き場所は OS の資格情報ストアだけ**で、自前の暗号化ファイルは作りません。

mod agent;
mod agent_protocol;
mod enumerate;
mod one_time;
mod secrets;
pub mod vault;

pub use agent::{list_identities, AgentConnectError};
pub use agent_protocol::{
    fingerprint, parse_identities, request_identities, AgentError, AgentIdentity,
};
pub use one_time::{OneTimeKey, Verdict};
pub use secrets::{SecretError, SecretStore};
