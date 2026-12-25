//! Before a window goes away, its page saves what is still open: notes
//! and tasks save themselves shortly after the last key press, and a page
//! can't finish that once it is gone.
//!
//! The page gets a `save-work` event and answers through
//! `answer_farewell`.  It says at once that it is there, and may then
//! take its time, because it may have to ask the user.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;

use crate::windows;

/// A page that says nothing for this long hangs, or is still loading.
const FIRST_ANSWER: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The page is saving.
    Saving,
    /// The page is about to ask the user something.
    Asking,
    /// Everything is saved, or the user doesn't mind.
    Leave,
    /// The user wants to stay.
    Stay,
}

/// The windows that are asked right now, by label.
#[derive(Default)]
pub struct Farewells(Mutex<HashMap<String, mpsc::UnboundedSender<Answer>>>);

impl Farewells {
    /// `None` if this window is being asked already.
    fn begin(&self, label: &str) -> Option<mpsc::UnboundedReceiver<Answer>> {
        let mut asked = self.0.lock().expect("farewells lock poisoned");
        if asked.contains_key(label) {
            return None;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        asked.insert(label.to_string(), tx);
        Some(rx)
    }

    fn end(&self, label: &str) {
        self.0
            .lock()
            .expect("farewells lock poisoned")
            .remove(label);
    }

    pub fn answer(&self, label: &str, answer: Answer) {
        if let Some(tx) = self.0.lock().expect("farewells lock poisoned").get(label) {
            let _ = tx.send(answer);
        }
    }
}

/// Whether the window may go.
async fn wait_for(answers: &mut mpsc::UnboundedReceiver<Answer>, asking: impl Fn()) -> bool {
    let mut next = tokio::time::timeout(FIRST_ANSWER, answers.recv())
        .await
        .unwrap_or(None);
    loop {
        match next {
            Some(Answer::Saving) => {}
            Some(Answer::Asking) => asking(),
            Some(Answer::Leave) | None => return true,
            Some(Answer::Stay) => return false,
        }
        next = answers.recv().await;
    }
}

/// Let one window save its work.  `false`: the user wants to stay.  A
/// second try while the first one still waits goes through at once, so
/// that nobody is stuck with a page that hangs.
pub async fn save_window(app: &AppHandle, label: &str) -> bool {
    let farewells = app.state::<Farewells>();
    let Some(mut answers) = farewells.begin(label) else {
        return true;
    };
    let may_go = match app.emit_to(label, "save-work", ()) {
        Ok(()) => {
            wait_for(&mut answers, || {
                if let Some(window) = app.get_webview_window(label) {
                    windows::raise(&window);
                }
            })
            .await
        }
        Err(e) => {
            tracing::warn!("window '{label}' can't be told to save: {e}");
            true
        }
    };
    farewells.end(label);
    may_go
}

/// The same for all windows, before the app ends.
pub async fn save_all(app: &AppHandle) -> bool {
    let labels = app.webview_windows().into_keys();
    let all = labels
        .filter(|label| windows::is_primary_label(label))
        .map(|label| {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { save_window(&app, &label).await })
        })
        .collect::<Vec<_>>();
    let mut may_go = true;
    for window in all {
        may_go &= window.await.unwrap_or(true);
    }
    may_go
}

/// End the app once everything is saved.
pub fn quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if save_all(&app).await {
            app.exit(0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    async fn outcome(answers: &[Answer]) -> (bool, u32) {
        let all = Farewells::default();
        let mut rx = all.begin("main").unwrap();
        for answer in answers {
            all.answer("main", *answer);
        }
        // Closes the channel, as if the window was gone.
        all.end("main");
        let asked = Cell::new(0);
        let may_go = wait_for(&mut rx, || asked.set(asked.get() + 1)).await;
        (may_go, asked.get())
    }

    #[tokio::test]
    async fn the_page_decides() {
        use Answer::*;
        assert_eq!(outcome(&[Saving, Leave]).await, (true, 0));
        assert_eq!(outcome(&[Saving, Asking, Stay]).await, (false, 1));
        assert_eq!(outcome(&[Saving, Asking, Leave]).await, (true, 1));
        assert_eq!(outcome(&[]).await, (true, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_page_is_not_waited_for() {
        let all = Farewells::default();
        let mut rx = all.begin("main").unwrap();
        assert!(wait_for(&mut rx, || {}).await);
    }

    #[test]
    fn a_window_is_asked_once_at_a_time() {
        let all = Farewells::default();
        let _rx = all.begin("main").unwrap();
        assert!(all.begin("main").is_none());
        assert!(all.begin("profile-a").is_some());
        all.end("main");
        assert!(all.begin("main").is_some());
    }
}
