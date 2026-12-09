//! **端末を番号で指す口**（握りを取り返す・窓の大きさを伝える）。
//!
//! 接続の名前で指す口（`console_take` / `console_resize`）は、同じ接続に端末が
//! 2 本ある日に「どれの話か」を言えず、断ります（勝手に 1 本選ばないため）。
//! 画面の面は自分の番号を知っているので、**番号で指せば断られません。**
//! 面の［取り返す］が名前で指していた頃、2 枚並べた日に限って取り返せませんでした。

use sshboard_band::Actor;
use sshboard_diag::Stage;

use super::{held_by, who, Engine};
use crate::error::EngineError;

impl Engine {
    /// **番号で指した 1 本の握りを取る。**人は常に勝ちます。
    ///
    /// AI は、自分が握っている端末にしか通りません —— **ここでは人に尋ねません**
    /// （尋ねて握る道は `console_take` / `console_open`）。番号で指す口を、
    /// 人の許可を飛ばして握る裏口にしないためです。
    ///
    /// # Errors
    ///
    /// - その番号の端末が無い: [`EngineError::ConsoleNotOpen`]
    /// - AI が、人の握っている端末を指した: [`EngineError::ConsoleHeldByOther`]
    pub async fn console_take_of(&self, actor: Actor, id: u64) -> Result<(), EngineError> {
        let mut slot = self.console.lock().await;
        let Some(here) = slot.by_id_mut(id) else {
            // **無いものを取り返したことにしない。**止めるのと違い、
            // 「握った」と返すと人は打てるつもりで打ちます。
            return Err(EngineError::ConsoleNotOpen);
        };
        let on = here.connection.clone();
        let previous = here.holder;
        if actor != Actor::Human && previous != actor {
            drop(slot);
            self.diag.error(
                Stage::Exec,
                Some(&on),
                format!("握りを渡しませんでした（{}が握っています）", who(previous)),
                "AI は人から奪えません",
            );
            return Err(held_by(previous));
        }
        here.holder = actor;
        drop(slot);
        // **握りが移ったことを残す。**誰が打っていたのかを後から読めるように。
        self.diag.info(
            Stage::Exec,
            Some(&on),
            format!(
                "握りが{}から{}へ移りました（#{id}）",
                who(previous),
                who(actor)
            ),
        );
        let _ = self.console_changed.send_replace(Some(actor));
        self.publish_consoles().await;
        Ok(())
    }

    /// **番号で指した 1 本へ、窓の大きさを伝える。**握りに関係なく通します。
    ///
    /// # Errors
    ///
    /// その番号の端末が無い・まだシェルが立っていない: [`EngineError::ConsoleNotOpen`]
    pub async fn console_resize_of(
        &self,
        id: u64,
        cols: u32,
        rows: u32,
    ) -> Result<(), EngineError> {
        // **錠の外で送ります**（打鍵と同じ理由 —— 送りが詰まった日に全部を止めない）。
        let console = self
            .console
            .lock()
            .await
            .by_id(id)
            .and_then(|open| open.console.clone())
            .ok_or(EngineError::ConsoleNotOpen)?;
        Ok(console.resize(cols, rows).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sshboard_band::{Actor, Band};
    use sshboard_stream::OutputStream;

    use crate::{Engine, EngineError};

    /// どの接続の端末の話か。**繋ぎません**（握りの規則は SSH と無関係）。
    const ON: &str = "test-a";

    fn engine_in(dir: &tempfile::TempDir) -> Engine {
        let path = dir.path().join("connections.toml");
        std::fs::write(&path, "version = 1\n").expect("接続一覧を書けない");
        Engine::new(Band::new(), Arc::new(OutputStream::new()), path)
    }

    /// 同じ接続に、AI が握っている端末を 2 本置く。
    async fn two_held_by_the_ai(engine: &Engine) -> (u64, u64) {
        let mut slot = engine.console.lock().await;
        (slot.add(ON, Actor::Ai), slot.add(ON, Actor::Ai))
    }

    async fn holder_of(engine: &Engine, id: u64) -> Option<Actor> {
        engine
            .console
            .lock()
            .await
            .by_id(id)
            .map(|open| open.holder)
    }

    #[tokio::test]
    async fn the_person_takes_back_one_of_two_consoles_on_the_same_connection() {
        // Arrange
        let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
        let engine = engine_in(&dir);
        let (first, second) = two_held_by_the_ai(&engine).await;
        // **名前で指す口は断る**（これが、面の［取り返す］が効かなかった形）。
        let by_name = engine.console_take(Actor::Human, Some(ON)).await;
        assert!(
            matches!(by_name, Err(EngineError::ConsoleAmbiguous { open: 2 })),
            "2 本あるのに名前で取れた: {by_name:?}"
        );

        // Act
        let taken = engine.console_take_of(Actor::Human, second).await;

        // Assert —— **指した 1 本だけ**が人へ移る。
        assert!(taken.is_ok(), "番号で指しても取り返せない: {taken:?}");
        assert_eq!(holder_of(&engine, second).await, Some(Actor::Human));
        assert_eq!(
            holder_of(&engine, first).await,
            Some(Actor::Ai),
            "指していない端末の握りまで動いた"
        );
    }

    #[tokio::test]
    async fn the_ai_cannot_take_a_console_the_person_holds_by_number() {
        // Arrange
        let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
        let engine = engine_in(&dir);
        let id = engine.console.lock().await.add(ON, Actor::Human);

        // Act
        let refused = engine.console_take_of(Actor::Ai, id).await;

        // Assert —— **番号で指しても、AI は人から奪えない。**
        assert!(
            matches!(refused, Err(EngineError::ConsoleHeldByOther { .. })),
            "AI が番号で人から奪えた: {refused:?}"
        );
        assert_eq!(holder_of(&engine, id).await, Some(Actor::Human));
    }

    #[tokio::test]
    async fn taking_a_console_that_is_gone_says_so() {
        let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
        let engine = engine_in(&dir);

        let missing = engine.console_take_of(Actor::Human, 99).await;

        assert!(
            matches!(missing, Err(EngineError::ConsoleNotOpen)),
            "無い端末を取り返せたことになった: {missing:?}"
        );
    }

    #[tokio::test]
    async fn resizing_by_number_does_not_guess_between_two_consoles() {
        // **握りだけでシェルが立っていない**ので、送る先は無い。
        // 「2 本あります」ではなく「開いていません」で返ること（番号で指せている）。
        let dir = tempfile::tempdir().expect("一時ディレクトリが作れない");
        let engine = engine_in(&dir);
        let (first, _second) = two_held_by_the_ai(&engine).await;

        let resized = engine.console_resize_of(first, 100, 30).await;

        assert!(
            matches!(resized, Err(EngineError::ConsoleNotOpen)),
            "番号で指したのに、別の理由で断った: {resized:?}"
        );
    }
}
